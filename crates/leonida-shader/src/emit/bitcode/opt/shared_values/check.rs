//! Compares a program before the placement and after it with its merge: for the tests and
//! `leonida translate --list` ([`super::reported`]). Instruction numbers, types, functions
//! and constants are the same on both sides. It does not use the optimiser's own test of
//! equality ([`Module::key`]).
// Adapted: see docs/credits.md.

use std::collections::HashMap;

use super::super::*;
use crate::emit::bitcode::Block;

struct Side<'a> {
    insts: &'a [Inst],
    blocks: &'a [Block],
}

struct Trace {
    /// Per block, what stays where it is, in the order it runs, its operands as expressions.
    events: Vec<Vec<(u32, Ty, Op)>>,
    /// Per reached block, how it ends: the condition as an expression.
    exits: Vec<(Option<V>, usize, usize)>,
    made_in: Vec<usize>,
}

impl Module {
    /// Per instruction: whether an equal one above it may stand for it although it reads
    /// (constants, the host's own tables, buffers nothing writes).
    fn read_again(&self, tree: &Tree, passes: u32) -> Vec<bool> {
        let effects = self.effects();
        let every = (passes & FIXED != 0).then(|| !self.stores_to_buffers(&tree.order));
        let no_tex = (passes & FIXED != 0).then(|| !self.stores_to_textures(&tree.order));
        let mut again = vec![false; self.insts.len()];
        for &i in tree.order.iter().flat_map(|&b| &self.blocks[b].body) {
            if !matches!(self.insts[i as usize].op, Op::Call(..)) {
                continue;
            }
            again[i as usize] = match self.class(&effects, i) {
                Effect::Pure => passes & (REUSE | FIXED) != 0,
                Effect::Reads => {
                    every.is_some_and(|e| self.fixed_read(i, e))
                        || no_tex.is_some_and(|n| self.fixed_texture_read(i, n))
                }
                _ => false,
            };
        }
        again
    }

    /// Whether `op` must stay where it is: reads, barriers, other lanes, stores, joins, and
    /// every call not known.
    fn stays_put(&self, op: &Op) -> bool {
        match op {
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) | Op::Gep(..) => false,
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.strip_prefix("dx.op.").unwrap_or("");
                !self.runs_anywhere(name, args)
                    && !matches!(
                        name,
                        "createHandle" | "createHandleFromHeap" | "createHandleFromBinding" | "annotateHandle"
                    )
            }
            _ => true,
        }
    }

    fn trace(
        &self,
        side: &Side,
        tree: &Tree,
        known: &mut HashMap<(u32, Op), u32>,
        placed: Option<(&Trace, &[bool])>,
    ) -> Result<Trace, String> {
        let n = side.insts.len();
        let mut reads: HashMap<(u32, Op), Vec<u32>> = HashMap::new();
        let mut made_in = vec![usize::MAX; n];
        let mut stands: Vec<Option<V>> = vec![None; n];
        let mut events = vec![Vec::new(); side.blocks.len()];
        let mut exits = Vec::new();
        // A join stands for itself on both sides; what comes into it is compared below.
        for &b in &tree.order {
            for &p in &side.blocks[b].phis {
                made_in[p as usize] = b;
                stands[p as usize] = Some(V::Inst(p));
            }
        }
        let as_made = |stands: &[Option<V>], v: V| match v {
            V::Inst(i) => stands[i as usize],
            _ => Some(v),
        };
        for &b in &tree.order {
            for &id in &side.blocks[b].body {
                let i = id as usize;
                let ty = side.insts[i].ty;
                let mut op = side.insts[i].op.clone();
                let mut missing = false;
                map_operands(&mut op, |v| {
                    if let V::Inst(d) = v {
                        let at = made_in[d as usize];
                        missing |= at == usize::MAX || !tree.dominates(at, b);
                    }
                    as_made(&stands, v).unwrap_or(v)
                });
                if missing {
                    return Err(format!("block {b}, %{id}: an operand is not made above it"));
                }
                made_in[i] = b;
                // A read made one with an equal one above it is no change; a read that is
                // new, elsewhere, or gone without such a one is.
                if let Some((new, again)) = placed
                    && matches!(op, Op::Call(..))
                {
                    if again[i] {
                        reads.entry((ty.0, op.clone())).or_default().push(id);
                    } else if new.made_in[i] == usize::MAX
                        && let Some(first) = reads.get(&(ty.0, op.clone())).and_then(|all| {
                            all.iter().copied().find(|&j| tree.dominates(made_in[j as usize], b))
                        })
                    {
                        stands[i] = Some(V::Inst(first));
                        continue;
                    }
                }
                let number = if self.stays_put(&op) {
                    events[b].push((id, ty, op));
                    id
                } else {
                    // (whole numbers alone: the order of a float operation's operands stays)
                    if let Op::Bin(Bin::Add | Bin::Mul | Bin::And | Bin::Or | Bin::Xor, x, y, _) = &mut op
                        && matches!(self.types[ty.0 as usize], TypeDef::Int(_))
                        && *x > *y
                    {
                        std::mem::swap(x, y);
                    }
                    // (numbers of expressions come after those of instructions)
                    let next = (n + known.len()) as u32;
                    *known.entry((ty.0, op)).or_insert(next)
                };
                stands[i] = Some(V::Inst(number));
            }
            exits.push(match side.blocks[b].term {
                None => return Err(format!("block {b}: no end")),
                Some(Term::Ret) => (None, usize::MAX, usize::MAX),
                Some(Term::Br(to)) => (None, to, usize::MAX),
                Some(Term::CondBr(c, yes, no)) => {
                    if let V::Inst(i) = c
                        && (made_in[i as usize] == usize::MAX || !tree.dominates(made_in[i as usize], b))
                    {
                        return Err(format!("block {b}: its condition is not made above it"));
                    }
                    let c = as_made(&stands, c).ok_or_else(|| format!("block {b}: a condition not made"))?;
                    (Some(c), yes, no)
                }
            });
        }
        for &b in &tree.order {
            for &id in &side.blocks[b].phis {
                let Op::Phi(mut incoming) = side.insts[id as usize].op.clone() else {
                    return Err(format!("block {b}, %{id}: not a join"));
                };
                for (v, from) in &mut incoming {
                    if let V::Inst(i) = *v {
                        let at = made_in[i as usize];
                        if at == usize::MAX || !tree.dominates(at, *from) {
                            return Err(format!("block {b}, %{id}: a value from {from} is not made above it"));
                        }
                    }
                    *v = as_made(&stands, *v).ok_or_else(|| format!("block {b}: a joined value not made"))?;
                }
                events[b].push((id, side.insts[id as usize].ty, Op::Phi(incoming)));
            }
        }
        Ok(Trace { events, exits, made_in })
    }

    /// Whether the module computes what `insts` in `blocks` did, value by value: the same
    /// branches on the same expressions, the same reads, stores, barriers and wave
    /// operations of the same expressions in the same order, and no operand of a call that
    /// may read another lane made lower than it was.
    pub(super) fn check_placement(&self, insts: &[Inst], blocks: &[Block], passes: u32) -> Result<(), String> {
        let tree = self.dominator_tree();
        if self.blocks.len() != blocks.len() || self.insts.len() != insts.len() {
            return Err("blocks or instructions made".into());
        }
        let mut known = HashMap::new();
        let new = self.trace(&Side { insts: &self.insts, blocks: &self.blocks }, &tree, &mut known, None)?;
        let again = self.read_again(&tree, passes);
        let old = self.trace(&Side { insts, blocks }, &tree, &mut known, Some((&new, &again)))?;
        for (k, &b) in tree.order.iter().enumerate() {
            if old.exits[k] != new.exits[k] {
                return Err(format!("block {b}: it ends otherwise"));
            }
            if old.events[b] != new.events[b] {
                let at = old.events[b].iter().zip(&new.events[b]).take_while(|(a, b)| a == b).count();
                return Err(format!("block {b}: step {at} is another, or gone"));
            }
            for &(id, ..) in &old.events[b] {
                let (Op::Call(f, before), Op::Call(_, after)) = (&insts[id as usize].op, &self.insts[id as usize].op)
                else {
                    continue;
                };
                let name = &self.funcs[*f as usize].name;
                if !name.starts_with("dx.op.waveReadLaneAt")
                    && !name.starts_with("dx.op.quad")
                    && self.reads_own_lane(*f, before)
                {
                    continue;
                }
                for (&x, &y) in before.iter().zip(after) {
                    if let (V::Inst(x), V::Inst(y)) = (x, y)
                        && !tree.dominates(new.made_in[y as usize], old.made_in[x as usize])
                    {
                        return Err(format!("block {b}, %{id}: an operand of {name} is made lower than it was"));
                    }
                }
            }
        }
        Ok(())
    }
}
