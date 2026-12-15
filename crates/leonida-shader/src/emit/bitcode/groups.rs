//! One raw load of two to four dwords in place of as many one-dword raw loads of adjacent dwords
//! (`shader::CBV_RAW_GROUPS`), where it reads the same bits:
//!
//! - The loads read one dword each (component mask 1, a 32-bit overload, alignment 4, no element
//!   offset), lie in one block with no store, atomic, barrier or other call with an effect between
//!   them, go through the same handle value, and nothing reads their results but their first
//!   component.
//! - Their byte offsets are sums of the same terms and of constants `c, c + 4, ...`, modulo 2^32
//!   ([`Module::linear`]). At most four make a group; a longer run groups from its first dword.
//! - The code bounds the first dword's offset so that no dword's wraps (`Module::u32_bound` of it
//!   plus the group's bytes at most 2^32): each dword's offset is then the first one's plus its own
//!   bytes, exactly. The maximum of a shifted view (`lower.rs` `shifted_in`: `UMax(off + shift,
//!   off)`, `off + shift` or `off` where that wraps) is read through for dwords of the same shift:
//!   the bound is the sum's, so no dword's sum wraps either, and each maximum is its sum. A dword
//!   at a shifted view's byte 0 is read at the shift itself (`shifted_in` of the offset 0, or the
//!   clean-up's `UMax(x, 0) = x`), which is `0 + shift`: it joins that shift's dwords.
//! - The code puts the first dword's offset on four bytes (its low two bits known zero).
//!
//! The group's load is put where its first load was. Past a view's end, each dword of a wider raw
//! load reads zero as the one-dword load did (`buffer_tests`
//! `groups_read_what_their_dwords_read_including_across_a_view_s_end`; the heap-bounds conformance
//! test, `docs/design.md`).

use std::collections::{BTreeSet, HashMap, HashSet};

use super::opt::Effect;
use super::{Bin, Const, Inst, Module, Op, V, for_each_operand};

/// A term of an offset's sum ([`Module::linear`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Part {
    Val(V),
    /// The sum of these parts with its low `.1` bits cleared.
    Masked(Vec<Part>, u8),
}

/// What the loads of a group share.
#[derive(PartialEq, Eq, Hash)]
struct Key {
    handle: V,
    func: u32,
    /// The shift of a shifted view's maximum, read through ([`Module::through_shift`]), or of a
    /// dword at its byte 0.
    shift: Option<V>,
    parts: Vec<Part>,
}

/// A one-dword load that may join a group.
#[derive(Clone, Copy)]
struct Word {
    /// Its place in its block's body, and its instruction.
    at: usize,
    inst: u32,
    /// The constant of its offset's sum.
    c: u32,
    /// Its offset, through a shifted view's maximum.
    offset: V,
}

/// A group to make: its block, the place of its first load there, its loads by dword, and the
/// offset its load reads at.
struct Group {
    block: usize,
    at: usize,
    words: Vec<u32>,
    offset: V,
}

impl Module {
    /// Merges groups of adjacent one-dword raw loads (see the module); the loads it removed.
    pub(crate) fn group_raw_loads(&mut self) -> u32 {
        let loads = self.one_dword_loads();
        if loads.is_empty() {
            return 0;
        }
        let effects = self.effects();
        let mut groups = Vec::new();
        for b in 0..self.blocks.len() {
            self.groups_in(b, &loads, &effects, &mut groups);
        }
        self.make_groups(groups, &loads)
    }

    /// The one-dword raw loads whose results nothing reads but their first component: by load,
    /// the instructions that read it.
    fn one_dword_loads(&self) -> HashMap<u32, Vec<u32>> {
        let mut loads: HashMap<u32, Vec<u32>> = self
            .blocks
            .iter()
            .flat_map(|b| &b.body)
            .filter(|&&i| self.one_dword_load(i))
            .map(|&i| (i, Vec::new()))
            .collect();
        if loads.is_empty() {
            return loads;
        }
        let mut read_otherwise = Vec::new();
        for blk in &self.blocks {
            for &i in blk.phis.iter().chain(&blk.body) {
                let op = &self.insts[i as usize].op;
                let first = matches!(op, Op::Extract(_, 0));
                for_each_operand(op, |v| {
                    if let V::Inst(l) = v
                        && let Some(readers) = loads.get_mut(&l)
                    {
                        if first {
                            readers.push(i);
                        } else {
                            read_otherwise.push(l);
                        }
                    }
                });
            }
        }
        for l in read_otherwise {
            loads.remove(&l);
        }
        loads
    }

    /// Whether `i` is a raw load of one 32-bit dword at alignment 4, at a byte offset alone (its
    /// element offset undef, as a raw buffer's is; a structured buffer's names an element too).
    fn one_dword_load(&self, i: u32) -> bool {
        let Op::Call(f, a) = &self.insts[i as usize].op else { return false };
        let name = self.funcs[*f as usize].name.as_str();
        matches!(name, "dx.op.rawBufferLoad.f32" | "dx.op.rawBufferLoad.i32")
            && a.len() == 6
            && matches!(a[3], V::Const(k) if self.consts[k as usize].1 == Const::Undef)
            && self.int_value(a[4]) == Some(1)
            && self.int_value(a[5]) == Some(4)
    }

    /// The groups of block `b`, into `out`.
    fn groups_in(&self, b: usize, loads: &HashMap<u32, Vec<u32>>, effects: &[Effect], out: &mut Vec<Group>) {
        let body = &self.blocks[b].body;
        let place: HashMap<u32, usize> = body.iter().enumerate().map(|(at, &i)| (i, at)).collect();
        // Each load's offset through a shifted view's maximum, and the shifts read through: a load
        // at the shift itself is at byte 0 of that view, `0 + shift`, and joins its dwords. (Exact
        // for any value `v` read so. As a group's first dword, the group's bound is `v`'s, and the
        // others' `UMax(4k + v, 4k)` are `4k + v`, below 2^32. Behind a first dword
        // `UMax(off + v, off)`, `off` is 2^32 less the bytes between them, so the bound of that
        // sum does not fit and [`Module::group`] refuses the group.)
        let through: HashMap<u32, (V, Option<V>)> = body
            .iter()
            .filter(|i| loads.contains_key(i))
            .filter_map(|&i| match &self.insts[i as usize].op {
                Op::Call(_, a) => Some((i, self.through_shift(a[2]))),
                _ => None,
            })
            .collect();
        let shifts: HashSet<V> = through.values().filter_map(|&(_, shift)| shift).collect();
        let mut window: HashMap<Key, Vec<Word>> = HashMap::new();
        for (at, &i) in body.iter().enumerate() {
            let op = &self.insts[i as usize].op;
            let writes = match op {
                Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
                Op::Call(f, _) => effects[*f as usize] == Effect::Writes,
                _ => false,
            };
            if writes {
                self.close_window(b, &place, &mut window, out);
                continue;
            }
            let Op::Call(func, a) = op else { continue };
            if !loads.contains_key(&i) {
                continue;
            }
            let (offset, shift) = match through[&i] {
                (v, None) if shifts.contains(&v) => (v, Some(v)),
                t => t,
            };
            let mut parts = Vec::new();
            let c = self.linear(offset, 12, &mut parts);
            parts.sort();
            // (The overload is in the key: an f32 and an i32 load would make two results of
            // different types. The translator emits the f32 one only.)
            let key = Key { handle: a[1], func: *func, shift, parts };
            window.entry(key).or_default().push(Word { at, inst: i, c, offset });
        }
        self.close_window(b, &place, &mut window, out);
    }

    /// The groups of the loads gathered in `window` (of block `b`, its body's places `place`),
    /// into `out`; the window emptied.
    fn close_window(&self, b: usize, place: &HashMap<u32, usize>, window: &mut HashMap<Key, Vec<Word>>, out: &mut Vec<Group>) {
        for (_, mut words) in window.drain() {
            // (Of two loads of one dword, the first in the block joins a group.)
            words.sort_by_key(|w| w.c);
            words.dedup_by_key(|w| w.c);
            let mut i = 0;
            while i < words.len() {
                let mut j = i + 1;
                while j < words.len() && words[j - 1].c.checked_add(4) == Some(words[j].c) {
                    j += 1;
                }
                let mut k = i;
                while j - k >= 2 {
                    let n = (j - k).min(4);
                    out.extend(self.group(b, place, &words[k..k + n]));
                    k += n;
                }
                i = j;
            }
        }
    }

    /// The group of the loads `run` (adjacent dwords, the first first) of block `b`, if their
    /// first offset is proven on four bytes and below 2^32 by the group's bytes, and is there
    /// where the group's load goes.
    fn group(&self, b: usize, place: &HashMap<u32, usize>, run: &[Word]) -> Option<Group> {
        let first = run[0];
        let bytes = 4 * run.len() as u64;
        if u64::from(self.u32_bound(first.offset)) + bytes > 1 << 32 || self.low_zeros(first.offset, 8) < 2 {
            return None;
        }
        let at = run.iter().map(|w| w.at).min()?;
        if let V::Inst(i) = first.offset
            && place.get(&i).is_some_and(|&p| p >= at)
        {
            return None;
        }
        Some(Group { block: b, at, words: run.iter().map(|w| w.inst).collect(), offset: first.offset })
    }

    /// Puts each group's load where its first load was, gives its dwords to what read the loads
    /// it replaces, and takes those loads out: the loads removed.
    fn make_groups(&mut self, mut groups: Vec<Group>, loads: &HashMap<u32, Vec<u32>>) -> u32 {
        groups.sort_by_key(|g| (g.block, g.at));
        let mut gone = HashSet::new();
        let mut before: HashMap<(usize, usize), u32> = HashMap::new();
        let mut removed = 0;
        for g in groups {
            let Inst { ty, op: Op::Call(func, mut args) } = self.insts[g.words[0] as usize].clone() else {
                unreachable!("a group of loads")
            };
            args[2] = g.offset;
            args[4] = self.i8((1 << g.words.len()) - 1);
            let load = self.insts.len() as u32;
            self.insts.push(Inst { ty, op: Op::Call(func, args) });
            for (k, w) in g.words.iter().enumerate() {
                for &r in &loads[w] {
                    self.insts[r as usize].op = Op::Extract(V::Inst(load), k as u32);
                }
                gone.insert(*w);
            }
            before.insert((g.block, g.at), load);
            removed += g.words.len() as u32 - 1;
        }
        let blocks: BTreeSet<usize> = before.keys().map(|k| k.0).collect();
        for b in blocks {
            let old = std::mem::take(&mut self.blocks[b].body);
            let mut body = Vec::with_capacity(old.len());
            for (at, i) in old.into_iter().enumerate() {
                body.extend(before.get(&(b, at)));
                if !gone.contains(&i) {
                    body.push(i);
                }
            }
            self.blocks[b].body = body;
        }
        removed
    }

    /// `v` through the maximum of a shifted view (`lower.rs` `shifted_in`: `UMax(sum, off)`,
    /// `sum = off + shift`, `dx.op.binary.i32` 39; either order of each): the sum and the shift;
    /// `v` and none for anything else. (The maximum is the sum where the sum does not wrap, which
    /// the group's bound shows: [`Module::group`].)
    fn through_shift(&self, v: V) -> (V, Option<V>) {
        let op = |v: V| match v {
            V::Inst(i) => Some(&self.insts[i as usize].op),
            _ => None,
        };
        if let Some(Op::Call(f, a)) = op(v)
            && a.len() == 3
            && self.int_value(a[0]) == Some(39)
            && self.funcs[*f as usize].name == "dx.op.binary.i32"
        {
            for (sum, off) in [(a[1], a[2]), (a[2], a[1])] {
                if let Some(&Op::Bin(Bin::Add, x, y)) = op(sum) {
                    if x == off {
                        return (sum, Some(y));
                    }
                    if y == off {
                        return (sum, Some(x));
                    }
                }
            }
        }
        (v, None)
    }

    /// `v` as a sum of parts (pushed to `parts`) and the constant returned, modulo 2^32: through
    /// `add`, `sub` of a constant, `or` of a constant below the lowest bit `v` can have, and `and`
    /// with a mask that clears low bits (`(t + c) & !m` is `(t & !m) + c` where `c & m` is 0).
    fn linear(&self, v: V, depth: u32, parts: &mut Vec<Part>) -> u32 {
        if let Some(x) = self.int_value(v) {
            return x as u32;
        }
        let V::Inst(i) = v else {
            parts.push(Part::Val(v));
            return 0;
        };
        let k = |x: V| self.int_value(x).map(|k| k as u32);
        match self.insts[i as usize].op {
            _ if depth == 0 => {}
            Op::Bin(Bin::Add, x, y) => {
                let c = self.linear(x, depth - 1, parts);
                return c.wrapping_add(self.linear(y, depth - 1, parts));
            }
            Op::Bin(Bin::Sub, x, y) if k(y).is_some() => {
                return self.linear(x, depth - 1, parts).wrapping_sub(k(y).unwrap_or(0));
            }
            Op::Bin(Bin::Or, x, y) | Op::Bin(Bin::Or, y, x)
                if k(y).is_some_and(|c| u64::from(c) < 1u64 << self.low_zeros(x, 8)) =>
            {
                return self.linear(x, depth - 1, parts).wrapping_add(k(y).unwrap_or(0));
            }
            Op::Bin(Bin::And, x, y) if k(y).is_some_and(|c| !c != 0 && (!c & (!c).wrapping_add(1)) == 0) => {
                let low = !k(y).unwrap_or(0);
                let mut inner = Vec::new();
                let c = self.linear(x, depth - 1, &mut inner);
                if c & low == 0 && !inner.is_empty() {
                    inner.sort();
                    parts.push(Part::Masked(inner, low.count_ones() as u8));
                    return c;
                }
            }
            _ => {}
        }
        parts.push(Part::Val(v));
        0
    }

    /// The low bits of the `i32` value `v` known to be zero (32 for zero).
    fn low_zeros(&self, v: V, depth: u32) -> u32 {
        if let Some(x) = self.int_value(v) {
            return (x as u32).trailing_zeros();
        }
        let V::Inst(i) = v else { return 0 };
        if depth == 0 {
            return 0;
        }
        let z = |x: V| self.low_zeros(x, depth - 1);
        match self.insts[i as usize].op {
            Op::Bin(Bin::Shl, x, s) => self.int_value(s).filter(|s| (0..32).contains(s)).map_or(0, |s| (z(x) + s as u32).min(32)),
            Op::Bin(Bin::Mul, x, y) => (z(x) + z(y)).min(32),
            Op::Bin(Bin::And, x, y) => z(x).max(z(y)),
            Op::Bin(Bin::Add, x, y) | Op::Bin(Bin::Or, x, y) | Op::Select(_, x, y) => z(x).min(z(y)),
            _ => 0,
        }
    }
}

#[cfg(test)]
impl Module {
    /// For tests: the raw loads of the module, in block order: component mask, the bound of the
    /// offset ([`Module::u32_bound`]) and alignment.
    pub(crate) fn raw_loads(&self) -> Vec<(u8, u32, i64)> {
        self.blocks
            .iter()
            .flat_map(|b| &b.body)
            .filter_map(|&i| match &self.insts[i as usize].op {
                super::Op::Call(f, a) if self.funcs[*f as usize].name.starts_with("dx.op.rawBufferLoad.") => Some((
                    self.int_value(a[4]).map_or(0, |m| m as u8),
                    self.u32_bound(a[2]),
                    self.int_value(a[5]).unwrap_or(0),
                )),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Bin, Module, Op, Term, V};

    /// What a test module reads with: its block, two handles, its load and store functions, the
    /// integer `dx.op.binary` (UMax, UMin) and the barrier.
    struct Reads {
        m: Module,
        b: usize,
        h: [V; 2],
        load: V,
        store: V,
        binary: V,
        barrier: V,
        /// Each load's first component, in the order the loads were made.
        firsts: Vec<V>,
    }

    impl Reads {
        fn new() -> Self {
            let mut m = Module::default();
            let (i32t, f32t, i8t) = (m.int(32), m.float(), m.int(8));
            let i8p = m.ptr(i8t);
            let handle = m.named_struct("dx.types.Handle", vec![i8p]);
            let ret = m.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
            let load_ty = m.func_ty(ret, vec![i32t, handle, i32t, i32t, i8t, i32t]);
            let load = m.function("dx.op.rawBufferLoad.f32", load_ty, Some(Attr::ReadOnly), false);
            let void = m.void();
            let store_ty = m.func_ty(void, vec![i32t, handle, i32t, i32t, f32t, f32t, f32t, f32t, i8t, i32t]);
            let store = m.function("dx.op.rawBufferStore.f32", store_ty, Some(Attr::NoUnwind), false);
            let binary_ty = m.func_ty(i32t, vec![i32t, i32t, i32t]);
            let binary = m.function("dx.op.binary.i32", binary_ty, Some(Attr::ReadNone), false);
            let barrier_ty = m.func_ty(void, vec![i32t, i32t]);
            let barrier = m.function("dx.op.barrier", barrier_ty, Some(Attr::NoDuplicate), false);
            let b = m.new_block();
            // (Two distinct handles: their own instructions, as `annotateHandle` results are.)
            let pick_ty = m.func_ty(handle, vec![i32t]);
            let pick = m.function("dx.op.testHandle", pick_ty, Some(Attr::ReadNone), false);
            let (zero, one) = (m.i32(0), m.i32(1));
            let h = [m.call(b, pick, vec![zero]), m.call(b, pick, vec![one])];
            Self { m, b, h, load, store, binary, barrier, firsts: Vec::new() }
        }

        /// A one-dword load through handle `h` at byte `off`; its first component is kept.
        fn read(&mut self, h: usize, off: V) {
            self.read_as(h, off, 1, 4);
        }

        /// A raw load of component mask `mask` at alignment `align` through handle `h` at byte
        /// `off`; its first component is kept.
        fn read_as(&mut self, h: usize, off: V, mask: u8, align: u32) {
            let m = &mut self.m;
            let (op, i32t) = (m.i32(139), m.int(32));
            let (iu, mask, align) = (m.undef(i32t), m.i8(mask), m.i32(align));
            let r = m.call(self.b, self.load, vec![op, self.h[h], off, iu, mask, align]);
            let x = m.extract(self.b, r, 0);
            self.firsts.push(x);
        }

        /// `dx.op.binary.i32` of opcode `op` (39 UMax, 40 UMin) of `a` and `b`.
        fn binary(&mut self, op: u32, a: V, b: V) -> V {
            let op = self.m.i32(op);
            self.m.call(self.b, self.binary, vec![op, a, b])
        }

        /// A group barrier of mode `mode` (`dx.op.barrier`).
        fn barrier(&mut self, mode: u32) {
            let (op, mode) = (self.m.i32(80), self.m.i32(mode));
            self.m.call(self.b, self.barrier, vec![op, mode]);
        }

        fn read_at(&mut self, h: usize, off: u32) {
            let off = self.m.i32(off);
            self.read(h, off);
        }

        /// A store through handle 1 of the first value read.
        fn store(&mut self) {
            let m = &mut self.m;
            let (op, i32t) = (m.i32(140), m.int(32));
            let (iu, zero, mask, align) = (m.undef(i32t), m.i32(0), m.i8(1), m.i32(4));
            let x = self.firsts[0];
            m.call(self.b, self.store, vec![op, self.h[1], zero, iu, x, x, x, x, mask, align]);
        }

        /// Ends the block with a store of the first value read and merges: the loads removed. (The
        /// other values read are left unread: no clean-up runs in these tests to take them out.)
        fn merge(&mut self) -> u32 {
            self.store();
            self.m.terminate(self.b, Term::Ret);
            self.m.group_raw_loads()
        }

        /// The raw loads left in the block: component mask, offset and alignment.
        fn loads(&self) -> Vec<(i64, V, i64)> {
            let m = &self.m;
            m.blocks[self.b]
                .body
                .iter()
                .filter_map(|&i| match &m.insts[i as usize].op {
                    Op::Call(f, a) if m.funcs[*f as usize].name == "dx.op.rawBufferLoad.f32" => {
                        Some((m.int_value(a[4]).unwrap_or(-1), a[2], m.int_value(a[5]).unwrap_or(-1)))
                    }
                    _ => None,
                })
                .collect()
        }

        /// What each kept first component now reads: (load, component).
        fn sources(&self) -> Vec<(V, u32)> {
            self.firsts
                .iter()
                .map(|&x| match (x, &self.m.insts) {
                    (V::Inst(i), insts) => match insts[i as usize].op {
                        Op::Extract(r, k) => (r, k),
                        ref o => panic!("not an extract: {o:?}"),
                    },
                    _ => panic!("not an instruction"),
                })
                .collect()
        }

        fn k(&mut self, x: u32) -> V {
            self.m.i32(x)
        }
    }

    #[test]
    fn four_adjacent_dwords_are_one_load_of_four() {
        let mut r = Reads::new();
        (0..4).for_each(|k| r.read_at(0, 16 + 4 * k));
        assert_eq!(r.merge(), 3);
        let at = r.k(16);
        assert_eq!(r.loads(), [(15, at, 4)]);
        let s = r.sources();
        assert!(s.iter().all(|&(load, _)| load == s[0].0), "one load serves every word: {s:?}");
        assert_eq!(s.iter().map(|&(_, k)| k).collect::<Vec<_>>(), [0, 1, 2, 3]);
    }

    #[test]
    fn words_read_out_of_order_take_their_own_components() {
        let mut r = Reads::new();
        [8, 0, 4].into_iter().for_each(|off| r.read_at(0, off));
        assert_eq!(r.merge(), 2);
        let at = r.k(0);
        assert_eq!(r.loads(), [(7, at, 4)]);
        assert_eq!(r.sources().iter().map(|&(_, k)| k).collect::<Vec<_>>(), [2, 0, 1]);
    }

    #[test]
    fn a_gap_leaves_a_pair_and_a_single() {
        let mut r = Reads::new();
        [0, 4, 12].into_iter().for_each(|off| r.read_at(0, off));
        assert_eq!(r.merge(), 1);
        let (a, b) = (r.k(0), r.k(12));
        assert_eq!(r.loads(), [(3, a, 4), (1, b, 4)]);
    }

    #[test]
    fn five_adjacent_dwords_are_four_and_one() {
        let mut r = Reads::new();
        (0..5).for_each(|k| r.read_at(0, 4 * k));
        assert_eq!(r.merge(), 3);
        let (a, b) = (r.k(0), r.k(16));
        assert_eq!(r.loads(), [(15, a, 4), (1, b, 4)]);
    }

    #[test]
    fn a_store_between_keeps_the_loads_apart() {
        let mut r = Reads::new();
        r.read_at(0, 0);
        r.store();
        r.read_at(0, 4);
        assert_eq!(r.merge(), 0);
        assert_eq!(r.loads().len(), 2);
    }

    #[test]
    fn loads_through_different_handles_stay_apart() {
        let mut r = Reads::new();
        r.read_at(0, 0);
        r.read_at(1, 4);
        assert_eq!(r.merge(), 0);
        assert_eq!(r.loads().len(), 2);
    }

    #[test]
    fn a_base_not_on_four_bytes_is_not_merged() {
        // Constants 2, 6, 10, 14 apart by four, from a byte the dwords do not begin on.
        let mut r = Reads::new();
        (0..4).for_each(|k| r.read_at(0, 2 + 4 * k));
        assert_eq!(r.merge(), 0);
        // A bounded base the code does not put on four bytes.
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let x = r.m.undef(i32t);
        let twenty = r.k(20);
        let base = r.m.bin(b, Bin::LShr, x, twenty);
        for k in 0..4 {
            let c = r.k(4 * k);
            let off = r.m.bin(b, Bin::Add, base, c);
            r.read(0, off);
        }
        assert_eq!(r.merge(), 0);
    }

    #[test]
    fn an_unbounded_base_is_not_merged() {
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let x = r.m.undef(i32t);
        let four = r.k(4);
        let base = r.m.bin(b, Bin::Shl, x, four);
        for k in 0..4 {
            let c = r.k(4 * k);
            let off = r.m.bin(b, Bin::Add, base, c);
            r.read(0, off);
        }
        assert_eq!(r.merge(), 0, "the base may lie within 16 bytes of 2^32");
    }

    /// Whether every operand an instruction of the block reads from the block is made before it.
    fn made_before_read(r: &Reads) -> bool {
        let body = &r.m.blocks[r.b].body;
        let mut made = std::collections::HashSet::new();
        body.iter().all(|&i| {
            let mut ok = true;
            super::super::for_each_operand(&r.m.insts[i as usize].op, |v| {
                if let V::Inst(j) = v
                    && body.contains(&j)
                    && !made.contains(&j)
                {
                    ok = false;
                }
            });
            made.insert(i);
            ok
        })
    }

    #[test]
    fn a_group_s_load_never_reads_an_offset_made_after_its_place() {
        // The dwords in reverse order, each offset made just before its load: the lowest dword's
        // offset is made after the first load, where a group's load would go.
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let x = r.m.undef(i32t);
        let mask = r.k(0xfff0);
        let base = r.m.bin(b, Bin::And, x, mask);
        for c in [12, 8, 4, 0] {
            let c = r.k(c);
            let off = r.m.bin(b, Bin::Add, base, c);
            r.read(0, off);
        }
        r.merge();
        assert!(made_before_read(&r), "a load reads an offset made after it");
    }

    #[test]
    fn offsets_rounded_down_to_16_bytes_group_only_where_they_are_the_same_sum() {
        // `(x + 16) & !15` is `(x & !15) + 16` for every `x`: one group with `(x & !15) + 20, 24, 28`.
        let rounded = |r: &mut Reads| {
            let (i32t, b) = (r.m.int(32), r.b);
            let raw = r.m.undef(i32t);
            let k = r.k(0xfff);
            let x = r.m.bin(b, Bin::And, raw, k);
            let down = r.k(!15);
            let base = r.m.bin(b, Bin::And, x, down);
            (x, base, down)
        };
        let mut r = Reads::new();
        let (x, base, down) = rounded(&mut r);
        let b = r.b;
        let sixteen = r.k(16);
        let up = r.m.bin(b, Bin::Add, x, sixteen);
        let first = r.m.bin(b, Bin::And, up, down);
        r.read(0, first);
        for c in [20, 24, 28] {
            let c = r.k(c);
            let off = r.m.bin(b, Bin::Add, base, c);
            r.read(0, off);
        }
        assert_eq!(r.merge(), 3);
        // `(x + 8) & !15` is not `(x & !15) + 8` (it is `+ 16` where `x & 15` is 8 or more): it does
        // not group with `(x & !15) + 12`.
        let mut r = Reads::new();
        let (x, base, down) = rounded(&mut r);
        let b = r.b;
        let eight = r.k(8);
        let up = r.m.bin(b, Bin::Add, x, eight);
        let first = r.m.bin(b, Bin::And, up, down);
        r.read(0, first);
        let twelve = r.k(12);
        let off = r.m.bin(b, Bin::Add, base, twelve);
        r.read(0, off);
        assert_eq!(r.merge(), 0);
    }

    #[test]
    fn an_or_is_a_sum_only_below_the_lowest_bit_its_base_can_have() {
        // `x | 4` and `x | 8` with `x` on 16 bytes are `x + 4` and `x + 8`: one group with `x` and
        // `x | 12`. With `x` on 4 bytes only they are not (`x = 4`: bytes 4 and 12).
        for (step, merged) in [(4, 3), (2, 0)] {
            let mut r = Reads::new();
            let (i32t, b) = (r.m.int(32), r.b);
            let y = r.m.undef(i32t);
            let ff = r.k(0xff);
            let low = r.m.bin(b, Bin::And, y, ff);
            let step = r.k(step);
            let x = r.m.bin(b, Bin::Shl, low, step);
            r.read(0, x);
            for c in [4, 8, 12] {
                let c = r.k(c);
                let off = r.m.bin(b, Bin::Or, x, c);
                r.read(0, off);
            }
            assert_eq!(r.merge(), merged);
        }
    }

    #[test]
    fn a_maximum_is_read_through_only_as_a_shifted_view_s() {
        // Not the shape `lower.rs` `shifted_in` makes, and each may give another value than the sum
        // for some dwords: `UMax(off + shift, z)` with `z` another value than `off`, `UMax(z + shift,
        // off)` whose sum is not of `off`, and the minimum `UMin(off + shift, off)` (`off` where the
        // sum does not wrap).
        type Shape = fn(&mut Reads, V, V, V) -> V;
        let shapes: [(&str, Shape); 3] = [
            ("UMax(off + shift, z)", |r, off, shift, z| {
                let sum = r.m.bin(r.b, Bin::Add, off, shift);
                r.binary(39, sum, z)
            }),
            ("UMax(z + shift, off)", |r, off, shift, z| {
                let sum = r.m.bin(r.b, Bin::Add, z, shift);
                r.binary(39, sum, off)
            }),
            ("UMin(off + shift, off)", |r, off, shift, _| {
                let sum = r.m.bin(r.b, Bin::Add, off, shift);
                r.binary(40, sum, off)
            }),
        ];
        for (what, shape) in shapes {
            let mut r = Reads::new();
            let (i32t, b) = (r.m.int(32), r.b);
            let (raw, z) = (r.m.undef(i32t), r.m.undef(i32t));
            let mask = r.k(0xfc);
            let shift = r.m.bin(b, Bin::And, raw, mask);
            for o in [0x20, 0x24, 0x28, 0x2c] {
                let off = r.k(o);
                let at = shape(&mut r, off, shift, z);
                r.read(0, at);
            }
            assert_eq!(r.merge(), 0, "{what}");
        }
    }

    #[test]
    fn a_maximum_of_the_same_terms_but_its_own_shift_is_kept_out_of_a_group() {
        // `x` on 16 bytes, at most 0xff0, read at `x`; then `UMax(K + (x + 12), K)` with
        // K = 0xffff_fff8: its sum is `x + 4` modulo 2^32, the same terms as `x` and 4 more, but
        // `K + x + 12` passes 2^32, so the maximum is K, not `x + 4`. Only the shift in the key
        // (`x + 12`, not `x`'s) keeps it out of `x`'s group, whose own bound is fine.
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let raw = r.m.undef(i32t);
        let mask = r.k(0xff0);
        let x = r.m.bin(b, Bin::And, raw, mask);
        r.read(0, x);
        let (big, twelve) = (r.k(0xffff_fff8), r.k(12));
        let shift = r.m.bin(b, Bin::Add, x, twelve);
        let sum = r.m.bin(b, Bin::Add, big, shift);
        let at = r.binary(39, sum, big);
        r.read(0, at);
        assert_eq!(r.merge(), 0);
    }

    #[test]
    fn a_barrier_between_keeps_the_loads_apart() {
        // (A group barrier of group memory alone, `1 | 8`, the mode ping-pong's exchanges keep:
        // device memory is not its business, and still nothing is merged across it.)
        for mode in [1 | 8, 1 | 2 | 8] {
            let mut r = Reads::new();
            r.read_at(0, 0);
            r.barrier(mode);
            r.read_at(0, 4);
            assert_eq!(r.merge(), 0, "mode {mode}");
            assert_eq!(r.loads().len(), 2);
        }
    }

    #[test]
    fn loads_of_more_than_a_dword_or_another_alignment_are_not_merged() {
        // A load of two dwords (mask 3), or of one at alignment 8, beside a one-dword load at the
        // next dword: only one-dword loads at alignment 4 join.
        for (mask, align) in [(3, 4), (1, 8)] {
            let mut r = Reads::new();
            let zero = r.k(0);
            r.read_as(0, zero, mask, align);
            r.read_at(0, 4);
            assert_eq!(r.merge(), 0, "mask {mask}, alignment {align}");
        }
    }

    #[test]
    fn a_structured_load_is_not_merged() {
        // An element offset (a structured buffer's) in place of undef: the byte offsets alone do not
        // say where the dwords are.
        let mut r = Reads::new();
        for k in 0..2 {
            let m = &mut r.m;
            let (op, element, mask, align) = (m.i32(139), m.i32(k), m.i8(1), m.i32(4));
            let off = m.i32(4 * k);
            let l = m.call(r.b, r.load, vec![op, r.h[0], off, element, mask, align]);
            let x = m.extract(r.b, l, 0);
            r.firsts.push(x);
        }
        assert_eq!(r.merge(), 0);
    }

    #[test]
    fn a_bounded_base_on_four_bytes_is_merged() {
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let x = r.m.undef(i32t);
        let mask = r.k(0xfff0);
        let base = r.m.bin(b, Bin::And, x, mask);
        for k in 0..4 {
            let c = r.k(4 * k);
            let off = r.m.bin(b, Bin::Add, base, c);
            r.read(0, off);
        }
        assert_eq!(r.merge(), 3);
        assert_eq!(r.loads().len(), 1);
    }

    #[test]
    fn dwords_up_to_2_32_are_merged_and_none_past_it() {
        // 0xffff_fff0..0xffff_fffc: the last dword ends at 2^32.
        let mut r = Reads::new();
        (0..4).for_each(|k| r.read_at(0, 0xffff_fff0 + 4 * k));
        assert_eq!(r.merge(), 3);
        // 0xffff_fff8, 0xffff_fffc, then 0 (wrapped): the wrapped dword is not adjacent.
        let mut r = Reads::new();
        [0xffff_fff8, 0xffff_fffc, 0].into_iter().for_each(|off| r.read_at(0, off));
        assert_eq!(r.merge(), 1);
        assert_eq!(r.loads().len(), 2);
    }

    #[test]
    fn a_load_read_past_its_first_component_is_not_merged() {
        let mut r = Reads::new();
        (0..2).for_each(|k| r.read_at(0, 4 * k));
        // (The status component of the second load.)
        let b = r.b;
        let V::Inst(x) = r.firsts[1] else { unreachable!() };
        let Op::Extract(second, _) = r.m.insts[x as usize].op else { unreachable!() };
        r.m.extract(b, second, 4);
        assert_eq!(r.merge(), 0);
    }

    /// `lower.rs` `shifted_in` of each dword's offset, as the clean-up leaves it: `UMax(off +
    /// shift, off)` (`off + shift`, or `off` where that wraps), and the shift itself at byte 0.
    fn read_shifted(r: &mut Reads, offs: &[u32], shift: V) {
        let b = r.b;
        for &o in offs {
            let at = if o == 0 {
                shift
            } else {
                let off = r.k(o);
                let biased = r.m.bin(b, Bin::Add, off, shift);
                r.binary(39, biased, off)
            };
            r.read(0, at);
        }
    }

    #[test]
    fn a_load_at_a_shifted_view_s_byte_0_joins_its_dwords() {
        // Byte 0 reads at the shift itself, `0 + shift`: one load of four at the shift.
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let raw = r.m.undef(i32t);
        let mask = r.k(0xfc);
        let shift = r.m.bin(b, Bin::And, raw, mask);
        read_shifted(&mut r, &[0, 4, 8, 12], shift);
        assert_eq!(r.merge(), 3);
        assert_eq!(r.loads(), [(15, shift, 4)]);
        assert_eq!(r.sources().iter().map(|&(_, k)| k).collect::<Vec<_>>(), [0, 1, 2, 3]);
    }

    #[test]
    fn a_view_s_byte_0_joins_only_the_dwords_of_its_own_shift() {
        // The dwords at 4, 8 and 12 through one shift are one load; the dword at byte 0 of another
        // view's shift is not theirs. (This documents the key: the terms differ already, so no
        // change of the key alone would join it.)
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let (raw, other) = (r.m.undef(i32t), r.m.undef(i32t));
        let mask = r.k(0xfc);
        let (shift, theirs) = (r.m.bin(b, Bin::And, raw, mask), r.m.bin(b, Bin::And, other, mask));
        read_shifted(&mut r, &[0], theirs);
        read_shifted(&mut r, &[4, 8, 12], shift);
        assert_eq!(r.merge(), 2);
        assert_eq!(r.loads().iter().map(|l| l.0).collect::<Vec<_>>(), [1, 7]);
    }

    #[test]
    fn a_byte_0_dword_behind_a_maximum_that_wraps_is_not_grouped() {
        // A shift `v = (raw & 0xf0) + 8` read at its byte 0, and `UMax(K + v, K)` with
        // K = 0xffff_fffc: its sum is `v - 4` modulo 2^32, the dword before `v`, but `K + v` passes
        // 2^32 for every `v`, so the maximum is K. The pair's first dword is that sum, whose bound
        // does not fit: no group.
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let raw = r.m.undef(i32t);
        let (mask, eight) = (r.k(0xf0), r.k(8));
        let low = r.m.bin(b, Bin::And, raw, mask);
        let v = r.m.bin(b, Bin::Add, low, eight);
        // (Both offsets made before the loads: the place check does not decide it.)
        let big = r.k(0xffff_fffc);
        let sum = r.m.bin(b, Bin::Add, big, v);
        let at = r.binary(39, sum, big);
        r.read(0, v);
        r.read(0, at);
        assert_eq!(r.merge(), 0);
    }

    #[test]
    fn a_shifted_view_s_maximum_is_read_in_either_operand_order() {
        // `UMax(sum, off)` or `UMax(off, sum)`, with `sum` as `off + shift` or `shift + off`.
        for (max_first, add_first) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut r = Reads::new();
            let (i32t, b) = (r.m.int(32), r.b);
            let raw = r.m.undef(i32t);
            let mask = r.k(0xfc);
            let shift = r.m.bin(b, Bin::And, raw, mask);
            for o in [0x20, 0x24, 0x28, 0x2c] {
                let off = r.k(o);
                let sum = if add_first { r.m.bin(b, Bin::Add, off, shift) } else { r.m.bin(b, Bin::Add, shift, off) };
                let at = if max_first { r.binary(39, sum, off) } else { r.binary(39, off, sum) };
                r.read(0, at);
            }
            assert_eq!(r.merge(), 3, "UMax with the sum first {max_first}, the sum's offset first {add_first}");
        }
    }

    #[test]
    fn dwords_through_a_bounded_shift_are_one_load_at_the_shifted_byte() {
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let raw = r.m.undef(i32t);
        let mask = r.k(0xfc);
        let shift = r.m.bin(b, Bin::And, raw, mask);
        read_shifted(&mut r, &[0x20, 0x24, 0x28, 0x2c], shift);
        assert_eq!(r.merge(), 3);
        let loads = r.loads();
        assert_eq!(loads.len(), 1);
        let V::Inst(at) = loads[0].1 else { panic!("a computed offset") };
        let k = r.k(0x20);
        assert!(
            matches!(r.m.insts[at as usize].op, Op::Bin(Bin::Add, x, s) if (x, s) == (k, shift) || (s, x) == (k, shift)),
            "read at the first dword's shifted byte"
        );
    }

    #[test]
    fn dwords_through_an_unbounded_shift_are_not_merged() {
        // (On four bytes, any size: only the bound keeps them apart.)
        let mut r = Reads::new();
        let (i32t, b) = (r.m.int(32), r.b);
        let raw = r.m.undef(i32t);
        let two = r.k(2);
        let shift = r.m.bin(b, Bin::Shl, raw, two);
        read_shifted(&mut r, &[0x20, 0x24, 0x28, 0x2c], shift);
        assert_eq!(r.merge(), 0);
    }

    #[test]
    fn a_group_whose_last_dword_may_pass_2_32_is_not_merged() {
        // A base of at most 0xffff_fff0: four dwords from it end by 2^32, four from 4 past it may not.
        for (from, merged) in [(0, 3), (4, 0)] {
            let mut r = Reads::new();
            let (i32t, b) = (r.m.int(32), r.b);
            let x = r.m.undef(i32t);
            let mask = r.k(0xffff_fff0);
            let base = r.m.bin(b, Bin::And, x, mask);
            for k in 0..4 {
                let c = r.k(from + 4 * k);
                let off = r.m.bin(b, Bin::Add, base, c);
                r.read(0, off);
            }
            assert_eq!(r.merge(), merged, "from {from}");
        }
    }
}
