//! Measurement only (local branch `perf/raw-read-coalesce`): the raw buffer loads of a finished
//! module, and how many of its one-dword loads one load of two to four dwords could read with the
//! same result. Read-only: the module is written as before.
//!
//! A group: one-dword loads (component mask 1, 32-bit overload) in one block with no store,
//! atomic, barrier or other call with an effect between them, through the same handle, at byte
//! offsets made of the same terms plus constants `c, c + 4, ...` (at most four). The offset of
//! each is first taken out of the raw access bound (`UMin` with `0x7fff_ffc0`, `Shader::op`) and
//! out of the select of a shifted view (`lower.rs` `shifted`: `off + shift`, or `off` where that
//! wraps). Proven: the IR bounds the first offset so that no word's offset wraps
//! (`Module::u32_bound(first) + 4n <= 2^32`); else the group needs a bounds proof.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::opt::{Effect, effect};
use super::{Bin, Cast, Const, Module, Op, Term, V, pred};
use crate::emit::shader::{ROOT_CBV_SPACE, SLOT_MEMORY, SLOT_SHIFTS, SLOT_STRIDES, SLOT_TABLES};

/// Origins of a load's handle, as indices of the census arrays.
pub const ORIGINS: [&str; 4] = ["host_tables", "memory_dir", "heap", "other"];

/// What [`Module::raw_load_census`] counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawLoadCensus {
    /// Modules counted (1 for one program; summed over programs).
    pub modules: u32,
    /// Raw loads by the highest component they read (index 1..=4).
    pub raw: [u32; 5],
    /// Raw loads in a block on a cycle (a loop).
    pub raw_in_loops: u32,
    /// One-dword raw loads by the origin of their handle ([`ORIGINS`]).
    pub single_by_origin: [u32; 4],
    /// Constant buffer row reads (`cbufferLoadLegacy`).
    pub cbuffer: u32,
    /// Typed buffer loads (`bufferLoad`).
    pub typed: u32,
    /// Groups of n one-dword loads (index n = 2..=4) whose first offset the IR bounds.
    pub proven: [u32; 5],
    /// Groups that fail only that bound.
    pub unproven: [u32; 5],
    /// Of the unproven groups: offsets through a shifted view's select; offsets bounded per word.
    pub unproven_shifted: u32,
    pub unproven_umin: u32,
    /// Of the unproven groups through a shifted view: those whose offset before the shift is a constant
    /// (only the host's shift is unbounded), and the loads they would remove.
    pub unproven_fixed: u32,
    pub saved_unproven_fixed: u32,
    /// Of the unproven groups: those proven where the host's documented bounds count too
    /// ([`Module::bound_host`]), and the loads they would remove; the rest needs a guard at run time.
    pub host_proven: u32,
    pub saved_host_proven: u32,
    /// Loads one load per group would remove (n - 1 per group), proven and unproven.
    pub saved_proven: u32,
    pub saved_unproven: u32,
    /// The same, of groups in a loop.
    pub saved_proven_in_loops: u32,
    pub saved_unproven_in_loops: u32,
    /// Loads in proven groups by origin ([`ORIGINS`]).
    pub proven_by_origin: [u32; 4],
    /// Loads in unproven groups by origin ([`ORIGINS`]).
    pub unproven_by_origin: [u32; 4],
}

impl RawLoadCensus {
    /// All raw loads.
    pub fn raw_total(&self) -> u32 {
        self.raw.iter().sum()
    }

    /// One-dword raw loads.
    pub fn singles(&self) -> u32 {
        self.raw[1]
    }

    /// Adds `o`'s counts to these.
    pub fn add(&mut self, o: &Self) {
        fn sum<const N: usize>(a: &mut [u32; N], b: &[u32; N]) {
            a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
        }
        self.modules += o.modules;
        sum(&mut self.raw, &o.raw);
        self.raw_in_loops += o.raw_in_loops;
        sum(&mut self.single_by_origin, &o.single_by_origin);
        self.cbuffer += o.cbuffer;
        self.typed += o.typed;
        sum(&mut self.proven, &o.proven);
        sum(&mut self.unproven, &o.unproven);
        self.unproven_shifted += o.unproven_shifted;
        self.unproven_umin += o.unproven_umin;
        self.unproven_fixed += o.unproven_fixed;
        self.saved_unproven_fixed += o.saved_unproven_fixed;
        self.host_proven += o.host_proven;
        self.saved_host_proven += o.saved_host_proven;
        self.saved_proven += o.saved_proven;
        self.saved_unproven += o.saved_unproven;
        self.saved_proven_in_loops += o.saved_proven_in_loops;
        self.saved_unproven_in_loops += o.saved_unproven_in_loops;
        sum(&mut self.proven_by_origin, &o.proven_by_origin);
        sum(&mut self.unproven_by_origin, &o.unproven_by_origin);
    }

    /// One line of `key=value` words.
    pub fn line(&self) -> String {
        let o = |a: &[u32; 4]| a.iter().map(u32::to_string).collect::<Vec<_>>().join("/");
        format!(
            "modules={} raw={} raw1={} raw2={} raw3={} raw4={} raw_loops={} single_origin={} cbuf={} typed={} \
             proven2={} proven3={} proven4={} unproven2={} unproven3={} unproven4={} unproven_shifted={} \
             unproven_umin={} unproven_fixed={} saved_unproven_fixed={} host_proven={} saved_host_proven={} saved_proven={} saved_unproven={} saved_proven_loops={} saved_unproven_loops={} \
             proven_origin={} unproven_origin={}",
            self.modules,
            self.raw_total(),
            self.raw[1],
            self.raw[2],
            self.raw[3],
            self.raw[4],
            self.raw_in_loops,
            o(&self.single_by_origin),
            self.cbuffer,
            self.typed,
            self.proven[2],
            self.proven[3],
            self.proven[4],
            self.unproven[2],
            self.unproven[3],
            self.unproven[4],
            self.unproven_shifted,
            self.unproven_umin,
            self.unproven_fixed,
            self.saved_unproven_fixed,
            self.host_proven,
            self.saved_host_proven,
            self.saved_proven,
            self.saved_unproven,
            self.saved_proven_in_loops,
            self.saved_unproven_in_loops,
            o(&self.proven_by_origin),
            o(&self.unproven_by_origin),
        )
    }
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    /// The census of each module finished on this thread since the last [`take`], by the digest
    /// of the container it was written into.
    static DONE: RefCell<Vec<([u8; 32], RawLoadCensus)>> = const { RefCell::new(Vec::new()) };
}

/// Whether modules finished on this thread are counted.
pub fn enabled() -> bool {
    ON.get()
}

/// Counts the modules finished on this thread from now on (or no longer).
pub fn set_enabled(on: bool) {
    ON.set(on);
}

/// Keeps `census` of the module written into `container`.
pub fn record(container: &[u8], census: RawLoadCensus) {
    let key = *blake3::hash(container).as_bytes();
    DONE.with(|d| {
        let mut d = d.borrow_mut();
        if d.len() >= 64 {
            d.remove(0);
        }
        d.push((key, census));
    });
}

/// The census of the module written into `container` (the last such), forgetting every census
/// kept on this thread.
pub fn take(container: &[u8]) -> Option<RawLoadCensus> {
    let key = *blake3::hash(container).as_bytes();
    DONE.with(|d| {
        let all = std::mem::take(&mut *d.borrow_mut());
        all.into_iter().rev().find(|(k, _)| *k == key).map(|(_, c)| c)
    })
}

/// A term of an offset's sum ([`Module::census_linear`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Part {
    Val(V),
    /// The sum of the parts with its low `.1` bits cleared.
    Masked(Vec<Part>, u8),
}

/// A load's offset taken apart ([`Module::peel`]).
struct Peeled {
    /// The offset without the bound and the shift select.
    at: V,
    umin: bool,
    shifted: bool,
    /// Shifted, and the offset before the shift is a constant.
    fixed: bool,
}

/// One one-dword load of a window, by its group key.
struct Single {
    c: u32,
    at: V,
    origin: usize,
    fixed: bool,
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    handle: V,
    umin: bool,
    shifted: bool,
    parts: Vec<Part>,
}

const RAW_BOUND: i64 = 0x7fff_ffc0;

impl Module {
    /// [`RawLoadCensus`] of `main` as it stands.
    pub(crate) fn raw_load_census(&self) -> RawLoadCensus {
        let mut out = RawLoadCensus { modules: 1, ..RawLoadCensus::default() };
        let in_loop = self.loop_blocks();
        for (b, blk) in self.blocks.iter().enumerate() {
            let looped = in_loop.get(b).copied().unwrap_or(false);
            let mut window: HashMap<Key, Vec<Single>> = HashMap::new();
            for &i in &blk.body {
                let inst = &self.insts[i as usize];
                let effect = match &inst.op {
                    Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => Effect::Writes,
                    Op::Call(f, _) => effect(&self.funcs[*f as usize]),
                    _ => Effect::Pure,
                };
                if effect == Effect::Writes {
                    self.close(&mut window, looped, &mut out);
                    continue;
                }
                let Op::Call(f, args) = &inst.op else { continue };
                let name = self.funcs[*f as usize].name.as_str();
                let Some(overload) = name.strip_prefix("dx.op.rawBufferLoad.") else {
                    if name.starts_with("dx.op.cbufferLoadLegacy.") {
                        out.cbuffer += 1;
                    } else if name.starts_with("dx.op.bufferLoad.") {
                        out.typed += 1;
                    }
                    continue;
                };
                // (opcode, handle, offset, element, mask, alignment)
                let mask = args.get(4).and_then(|&m| self.int_value(m)).map_or(0xf, |m| m as u8 & 0xf);
                let comps = (8 - mask.leading_zeros()).max(1) as usize;
                out.raw[comps.min(4)] += 1;
                out.raw_in_loops += u32::from(looped);
                if mask != 1 || !(overload == "f32" || overload == "i32") || args.len() < 3 {
                    continue;
                }
                let origin = self.origin(args[1]);
                out.single_by_origin[origin] += 1;
                let p = self.peel(args[2]);
                let mut parts = Vec::new();
                let c = self.census_linear(p.at, 12, &mut parts);
                parts.sort();
                let key = Key { handle: args[1], umin: p.umin, shifted: p.shifted, parts };
                window.entry(key).or_default().push(Single { c, at: p.at, origin, fixed: p.fixed });
            }
            self.close(&mut window, looped, &mut out);
        }
        out
    }

    /// The groups of the loads in `window`, counted into `out`; the window emptied.
    fn close(&self, window: &mut HashMap<Key, Vec<Single>>, looped: bool, out: &mut RawLoadCensus) {
        for (key, mut loads) in window.drain() {
            loads.sort_by_key(|l| l.c);
            loads.dedup_by_key(|l| l.c);
            let mut i = 0;
            while i < loads.len() {
                let mut j = i + 1;
                while j < loads.len() && loads[j - 1].c <= u32::MAX - 4 && loads[j].c == loads[j - 1].c + 4 {
                    j += 1;
                }
                // The run i..j, in groups of at most four from its first.
                let mut k = i;
                while j - k >= 2 {
                    let n = (j - k).min(4);
                    let first = &loads[k];
                    let proven = u64::from(self.u32_bound(first.at)) + 4 * n as u64 <= 1 << 32;
                    let saved = n as u32 - 1;
                    if proven {
                        out.proven[n] += 1;
                        out.saved_proven += saved;
                        out.saved_proven_in_loops += if looped { saved } else { 0 };
                        loads[k..k + n].iter().for_each(|l| out.proven_by_origin[l.origin] += 1);
                    } else {
                        out.unproven[n] += 1;
                        out.saved_unproven += saved;
                        out.saved_unproven_in_loops += if looped { saved } else { 0 };
                        out.unproven_shifted += u32::from(key.shifted);
                        out.unproven_umin += u32::from(key.umin);
                        if first.fixed {
                            out.unproven_fixed += 1;
                            out.saved_unproven_fixed += saved;
                        }
                        if u64::from(self.bound_host(first.at, 12)) + 4 * n as u64 <= 1 << 32 {
                            out.host_proven += 1;
                            out.saved_host_proven += saved;
                        }
                        loads[k..k + n].iter().for_each(|l| out.unproven_by_origin[l.origin] += 1);
                    }
                    k += n;
                }
                i = j;
            }
        }
    }

    /// The arguments of `v` if it is a call of `name`.
    fn call_of(&self, v: V, name: &str) -> Option<&[V]> {
        let V::Inst(i) = v else { return None };
        match &self.insts[i as usize].op {
            Op::Call(f, args) if self.funcs[*f as usize].name == name => Some(&args[..]),
            _ => None,
        }
    }

    /// The binding (first register, space, class) of a root handle `h`.
    fn binding(&self, h: V) -> Option<(i64, i64, i64)> {
        let annotated = self.call_of(h, "dx.op.annotateHandle")?;
        let made = self.call_of(*annotated.get(1)?, "dx.op.createHandleFromBinding")?;
        let V::Const(bind) = *made.get(1)? else { return None };
        let Const::Aggregate(fields) = &self.consts[bind as usize].1 else { return None };
        let field = |n: usize| match self.consts[*fields.get(n)? as usize].1 {
            Const::Int(x) => Some(x & 0xffff_ffff),
            _ => None,
        };
        Some((field(0)?, field(2)?, field(3)?))
    }

    /// Whether `v` is a dword the program read from the host's root SRV `t<slot>` in
    /// [`ROOT_CBV_SPACE`] (as an integer, or a float read as one).
    fn host_dword(&self, v: V, slot: u8) -> bool {
        let op = |v: V| match v {
            V::Inst(i) => Some(&self.insts[i as usize].op),
            _ => None,
        };
        let v = match op(v) {
            Some(&Op::Cast(Cast::Bitcast, x)) => x,
            _ => v,
        };
        let Some(&Op::Extract(r, 0)) = op(v) else { return false };
        let Some(Op::Call(f, args)) = op(r) else { return false };
        self.funcs[*f as usize].name.starts_with("dx.op.rawBufferLoad.")
            && args.get(1).and_then(|&h| self.binding(h))
                == Some((i64::from(slot), i64::from(ROOT_CBV_SPACE), 0))
    }

    /// [`Module::u32_bound`] where the host's documented bounds count too: a dword of its table of
    /// view shifts (`SLOT_SHIFTS`: 0, 4, 8 or 12, or 0x80 for a ray-tracing structure) is at most
    /// 0xff, and a list dword shifted left by 4 (`lower.rs` `in_heap`: the bytes' offset in the heap
    /// view, `HostHeap::heap_view`, which shows at most 2^29 bytes) is below 2^29.
    fn bound_host(&self, v: V, depth: u32) -> u32 {
        const ANY: u32 = u32::MAX;
        if let Some(x) = self.int_value(v) {
            return x as u32;
        }
        let V::Inst(i) = v else { return ANY };
        if depth == 0 {
            return ANY;
        }
        if self.host_dword(v, SLOT_SHIFTS) {
            return 0xff;
        }
        let b = |x: V| self.bound_host(x, depth - 1);
        let shift = |s: V| self.int_value(s).filter(|s| (0..32).contains(s));
        let fit = |x: u64| u32::try_from(x).unwrap_or(ANY);
        match &self.insts[i as usize].op {
            Op::Bin(Bin::Shl, x, s) if self.int_value(*s) == Some(4) && self.host_dword(*x, SLOT_TABLES) => (1 << 29) - 1,
            Op::Bin(Bin::And, x, y) => b(*x).min(b(*y)),
            Op::Bin(Bin::LShr, x, s) => shift(*s).map_or(ANY, |s| b(*x) >> s),
            Op::Bin(Bin::Shl, x, s) => shift(*s).map_or(ANY, |s| fit(u64::from(b(*x)) << s)),
            Op::Bin(Bin::Add, x, y) => fit(u64::from(b(*x)) + u64::from(b(*y))),
            Op::Bin(Bin::Mul, x, y) => fit(u64::from(b(*x)) * u64::from(b(*y))),
            Op::Bin(Bin::Or, x, y) => {
                let m = b(*x) | b(*y);
                if m == 0 { 0 } else { ANY >> m.leading_zeros() }
            }
            Op::Select(_, t, f) => b(*t).max(b(*f)),
            Op::Call(f, args)
                if self.funcs[*f as usize].name == "dx.op.binary.i32"
                    && args.len() == 3
                    && self.int_value(args[0]) == Some(40) =>
            {
                b(args[1]).min(b(args[2]))
            }
            _ => ANY,
        }
    }

    /// [`ORIGINS`] index of the handle `h`.
    fn origin(&self, h: V) -> usize {
        if self.from_heap(h) {
            return 2;
        }
        match self.binding(h) {
            Some((first, space, 0)) if space == i64::from(ROOT_CBV_SPACE) => {
                if [SLOT_TABLES, SLOT_SHIFTS, SLOT_STRIDES].map(i64::from).contains(&first) {
                    0
                } else if first == i64::from(SLOT_MEMORY) {
                    1
                } else {
                    3
                }
            }
            _ => 3,
        }
    }

    /// `v` out of the raw access bound and the select of a shifted view.
    fn peel(&self, mut v: V) -> Peeled {
        let inst = |v: V| match v {
            V::Inst(i) => Some(&self.insts[i as usize].op),
            _ => None,
        };
        let mut umin = false;
        if let Some(Op::Call(f, args)) = inst(v)
            && self.funcs[*f as usize].name == "dx.op.binary.i32"
            && args.len() == 3
            && self.int_value(args[0]) == Some(40)
            && self.int_value(args[2]) == Some(RAW_BOUND)
        {
            umin = true;
            v = args[1];
        }
        let (mut shifted, mut fixed) = (false, false);
        if let Some(&Op::Select(cond, x, b)) = inst(v)
            && let Some(&Op::Cmp(pred::IULT, cb, s)) = inst(cond)
            && cb == b
            && let Some(&Op::Bin(Bin::Add, p, q)) = inst(b)
            && ((p == x && q == s) || (p == s && q == x))
        {
            shifted = true;
            fixed = {
                let mut parts = Vec::new();
                self.census_linear(x, 12, &mut parts);
                parts.is_empty()
            };
            v = b;
        }
        Peeled { at: v, umin, shifted, fixed }
    }

    /// `v` as a sum of parts (pushed to `parts`) and the constant returned, modulo 2^32: through
    /// `add`, `sub` of a constant, `or` of a constant below the lowest bit `v` can have, and
    /// `and` with a mask that clears low bits (`(t + c) & !m` is `(t & !m) + c` where `c & m` is 0).
    fn census_linear(&self, v: V, depth: u32, parts: &mut Vec<Part>) -> u32 {
        if let Some(x) = self.int_value(v) {
            return x as u32;
        }
        let V::Inst(i) = v else {
            parts.push(Part::Val(v));
            return 0;
        };
        if depth == 0 {
            parts.push(Part::Val(v));
            return 0;
        }
        let d = depth - 1;
        match self.insts[i as usize].op {
            Op::Bin(Bin::Add, x, y) => {
                let a = self.census_linear(x, d, parts);
                a.wrapping_add(self.census_linear(y, d, parts))
            }
            Op::Bin(Bin::Sub, x, y) if self.int_value(y).is_some() => {
                let k = self.int_value(y).unwrap_or(0) as u32;
                self.census_linear(x, d, parts).wrapping_sub(k)
            }
            Op::Bin(Bin::Or, x, y) | Op::Bin(Bin::Or, y, x)
                if self.int_value(y).is_some_and(|k| {
                    let tz = self.census_low_zeros(x, 8);
                    tz >= 32 || u64::from(k as u32) < 1u64 << tz
                }) =>
            {
                let k = self.int_value(y).unwrap_or(0) as u32;
                self.census_linear(x, d, parts).wrapping_add(k)
            }
            Op::Bin(Bin::And, x, y)
                if self.int_value(y).is_some_and(|k| {
                    let m = !(k as u32);
                    m != 0 && m != u32::MAX && (m & (m + 1)) == 0
                }) =>
            {
                let m = !(self.int_value(y).unwrap_or(0) as u32);
                let mut inner = Vec::new();
                let c = self.census_linear(x, d, &mut inner);
                if c & m == 0 && !inner.is_empty() {
                    inner.sort();
                    parts.push(Part::Masked(inner, m.count_ones() as u8));
                    c
                } else {
                    parts.push(Part::Val(v));
                    0
                }
            }
            _ => {
                parts.push(Part::Val(v));
                0
            }
        }
    }

    /// Low bits of the `i32` value `v` known to be 0 (32 for 0).
    fn census_low_zeros(&self, v: V, depth: u32) -> u32 {
        if let Some(x) = self.int_value(v) {
            return (x as u32).trailing_zeros();
        }
        let V::Inst(i) = v else { return 0 };
        if depth == 0 {
            return 0;
        }
        let z = |x: V| self.census_low_zeros(x, depth - 1);
        match self.insts[i as usize].op {
            Op::Bin(Bin::Shl, x, s) => self.int_value(s).filter(|s| (0..32).contains(s)).map_or(0, |s| (z(x) + s as u32).min(32)),
            Op::Bin(Bin::Mul, x, y) => (z(x) + z(y)).min(32),
            Op::Bin(Bin::And, x, y) => z(x).max(z(y)),
            Op::Bin(Bin::Add, x, y) | Op::Bin(Bin::Or, x, y) => z(x).min(z(y)),
            Op::Select(_, x, y) => z(x).min(z(y)),
            _ => 0,
        }
    }

    /// For each block of `main`, whether it lies on a cycle (Tarjan's components, iteratively).
    fn loop_blocks(&self) -> Vec<bool> {
        let n = self.blocks.len();
        let succ = |b: usize| -> ([usize; 2], usize) {
            match self.blocks[b].term {
                Some(Term::Br(t)) => ([t, 0], 1),
                Some(Term::CondBr(_, t, f)) => ([t, f], 2),
                _ => ([0, 0], 0),
            }
        };
        const NONE: usize = usize::MAX;
        let (mut index, mut low, mut on) = (vec![NONE; n], vec![0; n], vec![false; n]);
        let (mut stack, mut work, mut next) = (Vec::new(), Vec::<(usize, usize)>::new(), 0);
        let mut looped = vec![false; n];
        for root in 0..n {
            if index[root] != NONE {
                continue;
            }
            index[root] = next;
            low[root] = next;
            next += 1;
            stack.push(root);
            on[root] = true;
            work.push((root, 0));
            while let Some(top) = work.len().checked_sub(1) {
                let (v, i) = work[top];
                let (to, len) = succ(v);
                if i < len {
                    work[top].1 += 1;
                    let w = to[i];
                    if w >= n {
                        continue;
                    }
                    if index[w] == NONE {
                        index[w] = next;
                        low[w] = next;
                        next += 1;
                        stack.push(w);
                        on[w] = true;
                        work.push((w, 0));
                    } else if on[w] {
                        low[v] = low[v].min(index[w]);
                    }
                    continue;
                }
                work.pop();
                if let Some(&(p, _)) = work.last() {
                    low[p] = low[p].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut comp = Vec::new();
                    while let Some(w) = stack.pop() {
                        on[w] = false;
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    let (to, len) = succ(v);
                    if comp.len() > 1 || to[..len].contains(&v) {
                        comp.into_iter().for_each(|w| looped[w] = true);
                    }
                }
            }
        }
        looped
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Attr, Bin, Module, V};

    /// A module with one block reading `offsets` (each one dword) through one root SRV handle.
    fn module_reading(build: impl FnOnce(&mut Module, usize, V) -> Vec<V>) -> Module {
        let mut m = Module::default();
        let i32t = m.int(32);
        let f32t = m.float();
        let i8t = m.int(8);
        let i8p = m.ptr(i8t);
        let handle_ty = m.named_struct("dx.types.Handle", vec![i8p]);
        let ret = m.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
        let load_ty = m.func_ty(ret, vec![i32t, handle_ty, i32t, i32t, i8t, i32t]);
        let load = m.function("dx.op.rawBufferLoad.f32", load_ty, Some(Attr::ReadOnly), false);
        let b = m.new_block();
        let h = m.undef(handle_ty);
        let offsets = build(&mut m, b, h);
        let op = m.i32(139);
        let iu = m.undef(i32t);
        let mask = m.i8(1);
        let align = m.i32(4);
        for off in offsets {
            m.call(b, load, vec![op, h, off, iu, mask, align]);
        }
        m
    }

    #[test]
    fn constant_offsets_four_apart_are_one_proven_group_of_four() {
        let m = module_reading(|m, _, _| (0..4).map(|k| m.i32(16 + 4 * k)).collect());
        let c = m.raw_load_census();
        assert_eq!(c.raw[1], 4);
        assert_eq!(c.proven[4], 1);
        assert_eq!(c.saved_proven, 3);
        assert_eq!(c.saved_unproven, 0);
    }

    #[test]
    fn a_computed_base_plus_constants_is_adjacent_but_unproven() {
        let m = module_reading(|m, b, _| {
            let i32t = m.int(32);
            let base = m.undef(i32t);
            (0..8)
                .map(|k| {
                    let k = m.i32(4 * k);
                    m.bin(b, Bin::Add, base, k)
                })
                .collect()
        });
        let c = m.raw_load_census();
        assert_eq!(c.unproven[4], 2);
        assert_eq!(c.saved_unproven, 6);
        assert_eq!(c.proven, [0; 5]);
    }

    #[test]
    fn fixed_offsets_through_a_shifted_view_are_unproven_and_fixed() {
        // `lower.rs` `shifted`: `off + shift`, or `off` where that wraps; the shift is loaded (unbounded).
        let m = module_reading(|m, b, _| {
            let i32t = m.int(32);
            let shift = m.undef(i32t);
            (0..4)
                .map(|k| {
                    let off = m.i32(64 + 4 * k);
                    let biased = m.bin(b, Bin::Add, off, shift);
                    let wrapped = m.cmp(b, super::super::pred::IULT, biased, shift);
                    m.select(b, wrapped, off, biased)
                })
                .collect()
        });
        let c = m.raw_load_census();
        assert_eq!(c.unproven[4], 1);
        assert_eq!(c.unproven_shifted, 1);
        assert_eq!(c.unproven_fixed, 1);
        assert_eq!(c.saved_unproven_fixed, 3);
        assert_eq!(c.saved_proven, 0);
    }

    #[test]
    fn a_shift_read_from_the_host_table_is_proven_with_the_host_bound() {
        // As `lower.rs` `shift_at` reads it: a float from `t253` in space 1, read as an integer.
        let m = module_reading(|m, b, h| {
            let (i32t, i8t, i1t) = (m.int(32), m.int(8), m.int(1));
            let handle_ty = m.type_of(h);
            let bind_ty = m.named_struct("dx.types.ResBind", vec![i32t, i32t, i32t, i8t]);
            let props_ty = m.named_struct("dx.types.ResourceProperties", vec![i32t, i32t]);
            let made_ty = m.func_ty(handle_ty, vec![i32t, bind_ty, i32t, i1t]);
            let made = m.function("dx.op.createHandleFromBinding", made_ty, Some(Attr::ReadNone), false);
            let ann_ty = m.func_ty(handle_ty, vec![i32t, handle_ty, props_ty]);
            let ann = m.function("dx.op.annotateHandle", ann_ty, Some(Attr::ReadNone), false);
            let fields = [m.i32(253), m.i32(253), m.i32(1), m.i8(0)];
            let bind = m.aggregate(bind_ty, &fields);
            let (op217, zero, no, op216) = (m.i32(217), m.i32(0), m.bool(false), m.i32(216));
            let raw = m.call(b, made, vec![op217, bind, zero, no]);
            let props = m.undef(props_ty);
            let table = m.call(b, ann, vec![op216, raw, props]);
            let f32t = m.float();
            let ret = m.named_struct("dx.types.ResRet.f32", vec![f32t, f32t, f32t, f32t, i32t]);
            let load_ty = m.func_ty(ret, vec![i32t, handle_ty, i32t, i32t, i8t, i32t]);
            let load = m.function("dx.op.rawBufferLoad.f32", load_ty, Some(Attr::ReadOnly), false);
            let (op139, slot, iu, mask, align) = (m.i32(139), m.i32(40), m.undef(i32t), m.i8(1), m.i32(4));
            let r = m.call(b, load, vec![op139, table, slot, iu, mask, align]);
            let f = m.extract(b, r, 0);
            let shift = m.cast(b, super::super::Cast::Bitcast, f, i32t);
            (0..4)
                .map(|k| {
                    let off = m.i32(64 + 4 * k);
                    let biased = m.bin(b, Bin::Add, off, shift);
                    let wrapped = m.cmp(b, super::super::pred::IULT, biased, shift);
                    m.select(b, wrapped, off, biased)
                })
                .collect()
        });
        let c = m.raw_load_census();
        assert_eq!(c.single_by_origin[0], 1, "the shift's own read is a host table's");
        assert_eq!(c.unproven[4], 1);
        assert_eq!(c.unproven_fixed, 1);
        assert_eq!(c.host_proven, 1);
        assert_eq!(c.saved_host_proven, 3);
    }

    #[test]
    fn a_masked_base_is_proven_and_a_gap_splits_the_run() {
        let m = module_reading(|m, b, _| {
            let i32t = m.int(32);
            let x = m.undef(i32t);
            let mask = m.i32(0xfff0);
            let base = m.bin(b, Bin::And, x, mask);
            [0, 4, 12]
                .into_iter()
                .map(|k| {
                    let k = m.i32(k);
                    m.bin(b, Bin::Add, base, k)
                })
                .collect()
        });
        let c = m.raw_load_census();
        assert_eq!(c.proven[2], 1);
        assert_eq!(c.saved_proven, 1);
        assert_eq!(c.unproven, [0; 5]);
    }
}
