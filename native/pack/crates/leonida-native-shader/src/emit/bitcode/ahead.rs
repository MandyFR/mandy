//! What a program loads around its branches, for the few programs that are quicker so (`by_hash::LOADS_MOVED`).
//!
//! The console's compiler laid these programs out for its own card. Two things cost on another one, each in programs of its own:
//! * [`Module::ask_ahead`]: what a branch loads first is waited for behind the branch, and the branch itself waited for what it goes by. Asked for
//!   ahead of the branch, both come at once.
//! * [`Module::load_where_read`]: what was loaded or worked out ahead of a branch, though one side of it alone reads that, is left out by all who
//!   take the other side.
//!
//! No value changes: no instruction is made, joined, reordered against one it depends on, or given other flags. What moves has no effect and gives
//! the same wherever it stands: arithmetic, and reads of what no shader here writes.
//!
//! **What is asked for ahead is asked for by lanes that would not have.** So only through a view that ends somewhere: outside of one there is nothing,
//! and no fault. A buffer given by its address alone has no end, so what is read through one stays; of constants a row the program names itself goes.
//! Nothing leaves a loop or enters one by this: a block with one way in is no loop's first.
use std::collections::{HashMap, HashSet};

use super::opt::Effect;
use super::{Const, Module, Op, Term, V, for_each_operand, successors};

/// The register space of the views in descriptor tables (`shader.rs`, `TABLE_SPACE`): those have an end.
const IN_TABLES: u64 = 2;
/// The bit of a view's properties by which it is written, too.
const WRITTEN: u64 = 1 << 12;
/// So much arithmetic goes along with one load.
const MOST_WITH_ONE: usize = 8;

impl Module {
    fn called(&self, v: V, name: &str) -> Option<&[V]> {
        let V::Inst(i) = v else { return None };
        let Op::Call(f, args) = &self.insts[i as usize].op else { return None };
        (self.funcs[*f as usize].name == name).then_some(&args[..])
    }

    /// Of a view that is only read: whether it lies in a table.
    fn only_read(&self, view: V) -> Option<bool> {
        let &[_, bound, V::Const(is)] = self.called(view, "dx.op.annotateHandle")? else { return None };
        let field = |of: u32, i: usize| {
            let Const::Aggregate(fields) = &self.consts[of as usize].1 else { return None };
            self.int_k(V::Const(*fields.get(i)?)).map(|k| k.1)
        };
        if field(is, 0)? & WRITTEN != 0 {
            return None;
        }
        Some(match self.called(bound, "dx.op.createHandleFromBinding") {
            Some(&[_, V::Const(at), ..]) => field(at, 2)? == IN_TABLES,
            _ => false,
        })
    }

    /// Instruction `i` loads something no shader here writes: whether that is right for a lane that would not have loaded it, too.
    fn loads(&self, i: u32) -> Option<bool> {
        let Op::Call(f, args) = &self.insts[i as usize].op else { return None };
        let name = self.funcs[*f as usize].name.strip_prefix("dx.op.")?;
        let of = name.split('.').next()?;
        match of {
            "cbufferLoadLegacy" => Some(args.get(2).is_some_and(|&row| self.int_k(row).is_some())),
            "rawBufferLoad" | "bufferLoad" | "textureLoad" | "sampleLevel" | "sampleCmpLevelZero" | "textureGather" => self.only_read(*args.get(1)?),
            _ => None,
        }
    }

    /// Instruction `i` works something out of its operands alone. (No view: one is made where it was.)
    fn works_out(&self, i: u32, effects: &[Effect]) -> bool {
        match &self.insts[i as usize].op {
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => true,
            Op::Call(f, _) => {
                let name = &self.funcs[*f as usize].name;
                effects[*f as usize] == Effect::Pure
                    && ["unary.", "unaryBits.", "binary.", "tertiary.", "legacyF16ToF32"].iter().any(|n| name.strip_prefix("dx.op.").is_some_and(|x| x.starts_with(n)))
            }
            _ => false,
        }
    }

    /// Instruction `i` makes a view of what is bound.
    fn binds(&self, i: u32) -> bool {
        ["dx.op.createHandleFromBinding", "dx.op.annotateHandle"].iter().any(|name| self.called(V::Inst(i), name).is_some())
    }

    /// The first `most` loads of a block behind a branch, with what they need, go ahead of the branch: one branch far, for each. One that waits for
    /// another of the block stays. How many went.
    pub(crate) fn ask_ahead(&mut self, most: usize) -> usize {
        let effects = self.effects();
        let tree = self.dominator_tree();
        let (mut gone, mut count) = (Vec::new(), 0);
        for b in 0..self.blocks.len() {
            let &[from] = &tree.preds[b][..] else { continue };
            if !matches!(self.blocks[from].term, Some(Term::CondBr(_, t, f)) if t != f) {
                continue;
            }
            let body = &self.blocks[b].body;
            let here: HashMap<u32, usize> = body.iter().enumerate().map(|(at, &i)| (i, at)).chain(self.blocks[b].phis.iter().map(|&i| (i, usize::MAX))).collect();
            let (mut goes, mut loads) = (HashSet::new(), 0);
            for (at, &i) in body.iter().enumerate() {
                if loads == most {
                    break;
                }
                if self.loads(i) != Some(true) {
                    continue;
                }
                let (mut with, mut work, mut may) = (HashSet::from([at]), vec![i], true);
                while let Some(of) = work.pop() {
                    for_each_operand(&self.insts[of as usize].op, |v| {
                        let V::Inst(v) = v else { return };
                        match here.get(&v) {
                            None => {}
                            Some(&at) if at != usize::MAX && (self.works_out(v, &effects) || self.binds(v)) => {
                                if with.insert(at) {
                                    work.push(v);
                                }
                            }
                            Some(_) => may = false,
                        }
                    });
                }
                if may && with.difference(&goes).count() <= MOST_WITH_ONE {
                    goes.extend(with);
                    loads += 1;
                }
            }
            if loads > 0 {
                count += loads;
                gone.push((b, from, goes));
            }
        }
        // (All at once: what goes ahead of one branch does not go on ahead of the next.)
        let mut ahead: HashMap<usize, Vec<u32>> = HashMap::new();
        for (b, from, goes) in gone {
            let body = std::mem::take(&mut self.blocks[b].body);
            let (go, stay): (Vec<_>, Vec<_>) = body.into_iter().enumerate().partition(|(at, _)| goes.contains(at));
            ahead.entry(from).or_default().extend(go.into_iter().map(|(_, i)| i));
            self.blocks[b].body = stay.into_iter().map(|(_, i)| i).collect();
        }
        for (from, go) in ahead {
            self.blocks[from].body.extend(go);
        }
        count
    }

    /// What one side of a branch alone reads is loaded and worked out there: as far down as all that reads it allows, but into no loop. How many
    /// instructions went.
    pub(crate) fn load_where_read(&mut self) -> usize {
        let effects = self.effects();
        let tree = self.dominator_tree();
        let n = self.blocks.len();
        let reached = |b: usize| tree.idom[b] != usize::MAX;
        let above = |a: usize, mut b: usize| {
            while tree.depth[b] > tree.depth[a] {
                b = tree.idom[b];
            }
            a == b
        };
        // How many loops a block is in.
        let mut rounds = vec![0u32; n];
        let mut last: HashMap<usize, Vec<usize>> = HashMap::new();
        for b in (0..n).filter(|&b| reached(b)) {
            for &to in successors(self.blocks[b].term).iter() {
                if above(to, b) {
                    last.entry(to).or_default().push(b);
                }
            }
        }
        for (first, mut work) in last {
            let mut inside = HashSet::from([first]);
            while let Some(b) = work.pop() {
                if inside.insert(b) {
                    work.extend(&tree.preds[b]);
                }
            }
            inside.into_iter().for_each(|b| rounds[b] += 1);
        }
        // Where each value is read: a join reads at the end of the block it comes from.
        let mut read: HashMap<u32, Vec<usize>> = HashMap::new();
        for b in (0..n).filter(|&b| reached(b)) {
            let block = &self.blocks[b];
            for &i in &block.phis {
                let Op::Phi(from) = &self.insts[i as usize].op else { continue };
                for &(v, at) in from {
                    if let V::Inst(v) = v {
                        read.entry(v).or_default().push(at);
                    }
                }
            }
            for &i in &block.body {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(v) = v {
                        read.entry(v).or_default().push(b);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(v), ..)) = block.term {
                read.entry(v).or_default().push(b);
            }
        }
        // From the lowest block up, and in each from its end: what makes a value comes after what reads it, and may follow it down.
        let mut low: Vec<usize> = (0..n).filter(|&b| reached(b)).collect();
        low.sort_by_key(|&b| std::cmp::Reverse(tree.depth[b]));
        let mut count = 0;
        for b in low {
            let mut stays = Vec::new();
            for i in std::mem::take(&mut self.blocks[b].body).into_iter().rev() {
                let to = self.lowest(i, b, &effects, read.get(&i).map_or(&[], Vec::as_slice), &tree.idom, &tree.depth, &rounds);
                // (Behind a branch at least once on the way, or nobody is spared it.)
                let (mut at, mut spared) = (to, false);
                while at != b {
                    let from = tree.idom[at];
                    spared |= tree.preds[at] == [from] && successors(self.blocks[from].term).len() == 2;
                    at = from;
                }
                if !spared {
                    stays.push(i);
                    continue;
                }
                self.blocks[to].body.insert(0, i);
                count += 1;
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(v) = v {
                        let at = read.get_mut(&v).expect("it was read here");
                        let was = at.iter().position(|&x| x == b).expect("in this block");
                        at[was] = to;
                    }
                });
            }
            stays.reverse();
            // (Above it nothing was put here yet but by blocks above, which come later.)
            self.blocks[b].body = stays;
        }
        count
    }

    /// The lowest block that is above all that reads instruction `i` of block `b`, in no loop that `b` is not in.
    #[allow(clippy::too_many_arguments)]
    fn lowest(&self, i: u32, b: usize, effects: &[Effect], read: &[usize], idom: &[usize], depth: &[usize], rounds: &[u32]) -> usize {
        let constant = matches!(&self.insts[i as usize].op, Op::Call(f, _) if self.funcs[*f as usize].name.starts_with("dx.op.cbufferLoadLegacy"));
        if constant || !(self.works_out(i, effects) || self.loads(i).is_some()) {
            return b;
        }
        let Some(mut to) = read.first().copied() else { return b };
        for &r in read {
            let mut r = r;
            while r != to {
                if depth[r] > depth[to] { r = idom[r] } else { to = idom[to] }
            }
        }
        while to != b && rounds[to] > rounds[b] {
            to = idom[to];
        }
        to
    }
}

#[cfg(test)]
mod tests;
