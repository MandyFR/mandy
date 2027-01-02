//! What a killed pixel would hand on is not worked out.
//!
//! The console takes a killed pixel's lane out of its mask and goes on: what is written to a register from there on leaves that lane as it was. Here each such
//! write became a choice, by the question that killed the pixel, between what the register held and what is new: and so the program works out, packs and
//! carries along numbers for pixels that write no target, no depth and no stencil.
//!
//! What such a lane holds still counts where somebody sees it: the other three of its quad, memory, the way the program goes, and the place of anything it reads.
//! What goes to the program's outputs alone and nowhere else is made as if the pixel lived. And no pixel is killed twice: the title's programs say so again in
//! front of each target.

use super::super::super::map_operands;
use super::super::dominates;
use super::*;

/// How far back from a question what makes it is learned, and how many choices in a row are passed.
const DEEP: u32 = 16;

/// Which values have one answer in every pixel that lives: per value the discards, as bits, behind which it is false, and those behind which it is true.
type Alive = HashMap<V, [u64; 2]>;

impl Module {
    /// Whether `i` only computes: then who sees what it gives sees what it is given, and nobody else does.
    fn lean_only_computes(&self, i: u32) -> bool {
        match &self.insts[i as usize].op {
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) | Op::Phi(_) => true,
            Op::Call(..) => matches!(self.lean_code(i), Some(6..=42 | 44..=56 | 130 | 131)),
            _ => false,
        }
    }

    /// Notes that `v` is `holds` in pixels that live behind the discard `bit`, and what makes it so.
    fn lean_learn_alive(&self, v: V, holds: bool, bit: u64, depth: u32, once: &impl Fn(V) -> bool, alive: &mut Alive) {
        let Some(depth) = depth.checked_sub(1).filter(|_| matches!(v, V::Inst(_)) && once(v)) else { return };
        alive.entry(v).or_default()[usize::from(holds)] |= bit;
        match self.lean_op_of(v) {
            Some(&Op::Bin(Bin::Or, a, b)) if !holds => [a, b].iter().for_each(|&v| self.lean_learn_alive(v, false, bit, depth, once, alive)),
            Some(&Op::Bin(Bin::And, a, b)) if holds => [a, b].iter().for_each(|&v| self.lean_learn_alive(v, true, bit, depth, once, alive)),
            Some(&Op::Bin(Bin::Xor, a, b)) => match (self.lean_int_k(a), self.lean_int_k(b)) {
                (None, Some((1, k))) => self.lean_learn_alive(a, holds != (k & 1 != 0), bit, depth, once, alive),
                (Some((1, k)), None) => self.lean_learn_alive(b, holds != (k & 1 != 0), bit, depth, once, alive),
                _ => {}
            },
            _ => {}
        }
    }

    /// What the question `c` is answered in a pixel that lives behind all discards of `behind`.
    fn lean_alive_says(&self, c: V, behind: u64, alive: &Alive, depth: u32) -> Option<bool> {
        if let Some((1, k)) = self.lean_int_k(c) {
            return Some(k & 1 != 0);
        }
        match alive.get(&c) {
            Some(known) if known[0] & behind != 0 => return Some(false),
            Some(known) if known[1] & behind != 0 => return Some(true),
            _ => {}
        }
        let depth = depth.checked_sub(1)?;
        let &Op::Bin(op, a, b) = self.lean_op_of(c)? else { return None };
        if self.lean_int_bits(self.type_of(c)) != Some(1) {
            return None;
        }
        let of = |v: V| self.lean_alive_says(v, behind, alive, depth);
        match op {
            Bin::Or => match (of(a), of(b)) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            },
            Bin::And => match (of(a), of(b)) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            },
            Bin::Xor => Some(of(a)? != of(b)?),
            _ => None,
        }
    }

    /// What `v` is in a pixel that lives behind all discards of `behind`: a value there already, or a truth.
    fn lean_alive_value(&mut self, mut v: V, behind: u64, alive: &Alive) -> V {
        for _ in 0..DEEP {
            let whole = self.lean_int_bits(self.type_of(v)) == Some(1);
            if whole
                && matches!(v, V::Inst(_))
                && let Some(holds) = self.lean_alive_says(v, behind, alive, 4)
            {
                return self.bool(holds);
            }
            v = match self.lean_op_of(v) {
                Some(&Op::Select(c, yes, no)) => match self.lean_alive_says(c, behind, alive, 4) {
                    Some(true) => yes,
                    Some(false) => no,
                    None => return v,
                },
                Some(&Op::Bin(op @ (Bin::Or | Bin::And), a, b)) if whole => {
                    let nothing = Some(op == Bin::And);
                    if self.lean_alive_says(a, behind, alive, 4) == nothing {
                        b
                    } else if self.lean_alive_says(b, behind, alive, 4) == nothing {
                        a
                    } else {
                        return v;
                    }
                }
                _ => return v,
            };
        }
        v
    }

    /// Whether anything changed.
    pub(super) fn lean_forget_killed(&mut self) -> bool {
        // (Each with its block, its place in that and its question.)
        let mut discards: Vec<(usize, u32, V)> = Vec::new();
        let mut made_in = vec![usize::MAX; self.insts.len()];
        for (b, block) in self.blocks.iter().enumerate() {
            for &i in block.phis.iter().chain(&block.body) {
                made_in[i as usize] = b;
                if let (Some(82), Op::Call(_, args)) = (self.lean_code(i), &self.insts[i as usize].op)
                    && let V::Inst(_) = args[1]
                {
                    discards.push((b, i, args[1]));
                }
            }
        }
        discards.truncate(63);
        if discards.is_empty() {
            return false;
        }
        let tree = self.dominator_tree();
        // (What is made anew in each round of a loop is not one value.)
        let once = |v: V| matches!(v, V::Inst(i) if made_in[i as usize] != usize::MAX && !self.lean_comes_again(made_in[i as usize]));
        let mut alive = Alive::new();
        for (n, &(.., c)) in discards.iter().enumerate() {
            self.lean_learn_alive(c, false, 1 << n, DEEP, &once, &mut alive);
        }
        // Which discards stand before all outputs that a value goes to; none where it goes elsewhere.
        let in_front = |b: usize| discards.iter().enumerate().filter(|(_, d)| dominates(&tree.idom, d.0, b)).fold(0u64, |all, (n, _)| all | 1 << n);
        // A pixel that is killed is not killed again. (In one block they stand as they were found.)
        let earlier = |n: usize, m: usize| if discards[m].0 == discards[n].0 { m < n } else { dominates(&tree.idom, discards[m].0, discards[n].0) };
        let before: HashMap<u32, u64> =
            (0..discards.len()).map(|n| (discards[n].1, (0..discards.len()).filter(|&m| earlier(n, m)).fold(0, |all, m| all | 1 << m))).collect();
        let mut behind = vec![u64::MAX; self.insts.len()];
        let mut open = Vec::new();
        let narrow = |v: V, to: u64, behind: &mut [u64], open: &mut Vec<u32>| {
            if let V::Inst(i) = v
                && behind[i as usize] & to != behind[i as usize]
            {
                behind[i as usize] &= to;
                open.push(i);
            }
        };
        for (b, block) in self.blocks.iter().enumerate() {
            if tree.idom[b] == usize::MAX {
                continue;
            }
            for &i in block.phis.iter().chain(&block.body).filter(|&&i| !self.lean_only_computes(i)) {
                let to = if self.lean_code(i) == Some(5) { in_front(b) } else { before.get(&i).copied().unwrap_or(0) };
                for_each_operand(&self.insts[i as usize].op, |v| narrow(v, to, &mut behind, &mut open));
            }
            if let Some(Term::CondBr(c, ..)) = block.term {
                narrow(c, 0, &mut behind, &mut open);
            }
        }
        while let Some(i) = open.pop() {
            if self.lean_only_computes(i) {
                let to = behind[i as usize];
                for_each_operand(&self.insts[i as usize].op, |v| narrow(v, to, &mut behind, &mut open));
            }
        }
        let mut changed = false;
        for b in 0..self.blocks.len() {
            if tree.idom[b] == usize::MAX {
                continue;
            }
            let here = in_front(b);
            for i in self.blocks[b].phis.iter().chain(&self.blocks[b].body).copied().collect::<Vec<_>>() {
                let behind = match self.lean_code(i) {
                    Some(5) => here,
                    Some(82) => before.get(&i).copied().unwrap_or(0),
                    _ if self.lean_only_computes(i) && behind[i as usize] != u64::MAX => behind[i as usize],
                    _ => 0,
                };
                if behind == 0 {
                    continue;
                }
                let mut op = self.insts[i as usize].op.clone();
                let mut other = false;
                map_operands(&mut op, |v| {
                    let is = self.lean_alive_value(*v, behind, &alive);
                    other |= is != *v;
                    *v = is;
                });
                if other {
                    let none = matches!(&op, Op::Call(_, args) if before.contains_key(&i) && self.lean_int_k(args[1]).is_some_and(|k| k.1 & 1 == 0));
                    if none {
                        self.blocks[b].body.retain(|&x| x != i);
                    }
                    self.insts[i as usize].op = op;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Whether a way leads from block `b` back to it.
    fn lean_comes_again(&self, b: usize) -> bool {
        let mut been = vec![false; self.blocks.len()];
        let mut open: Vec<usize> = successors(self.blocks[b].term).to_vec();
        while let Some(x) = open.pop() {
            if x == b {
                return true;
            }
            if !std::mem::replace(&mut been[x], true) {
                open.extend(successors(self.blocks[x].term).iter());
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
