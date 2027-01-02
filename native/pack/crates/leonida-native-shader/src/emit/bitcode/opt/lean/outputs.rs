//! Of a mesh program that asks twice whether its thread has a vertex: once to make it, once to hand it on.
//!
//! The console's programs make the vertex where its thread has one, then look at the triangles, and then hand the vertex on, behind the same question
//! again. In between all of it waits in registers, for the threads without a vertex too, which join a nought for each of its numbers. What is handed on
//! then goes to where it was made: no output of a mesh program is read by it, and it may come in any order with others.
//!
//! The two questions are the same only once the one between them is answered: whether the group has more vertices than it may have, or none. The counts
//! are fields of a few bits, so that is answered by how large and how small they can be ([`Module::lean_compare_ranges`]).

use super::super::super::{Block, map_operands};
use super::super::{Tree, dominates};
use super::*;

/// So many instructions are worked out a second time at the most for the outputs of one block.
const ANEW: usize = 64;

/// Where the outputs of a block may go: behind the last line of `end`, which goes on to `meet`.
struct Home {
    end: usize,
    meet: usize,
    /// The blocks from `meet` on to the one that asks again.
    between: Vec<usize>,
}

impl Module {
    /// The least that the whole number `v` of 32 bits can be.
    pub(super) fn lean_unsigned_min(&self, v: V, depth: u32) -> u64 {
        if let Some((_, k)) = self.lean_int_k(v) {
            return k;
        }
        let Some(depth) = depth.checked_sub(1) else { return 0 };
        let least = |v: V| self.lean_unsigned_min(v, depth);
        match self.lean_op_of(v) {
            Some(&Op::Bin(Bin::Add, a, b)) if self.lean_add_cannot_wrap(a, b, 32, 4) => least(a) + least(b),
            Some(&Op::Bin(Bin::Or, a, b)) => least(a).max(least(b)),
            Some(&Op::Select(_, a, b)) => least(a).min(least(b)),
            Some(op) => match (self.lean_binary_i32_operands(op, 39), self.lean_binary_i32_operands(op, 40)) {
                (Some((a, b)), _) => least(a).max(least(b)),
                (_, Some((a, b))) => least(a).min(least(b)),
                _ => 0,
            },
            None => 0,
        }
    }

    /// Whether `a` and `b` compare one way whatever they are, by how small and how large each can be.
    pub(super) fn lean_compare_ranges(&self, p: u8, a: V, b: V) -> Option<bool> {
        if self.lean_int_bits(self.type_of(a)) != Some(32) {
            return None;
        }
        let range = |v: V| (self.lean_unsigned_min(v, 4), self.lean_unsigned_max(v, 32, 4));
        let ((a0, a1), (b0, b1)) = (range(a), range(b));
        let all = u64::from(u32::MAX);
        if (a0, a1) == (0, all) && (b0, b1) == (0, all) {
            return None;
        }
        // (Numbers with a sign compare like those without as long as none has one.)
        let p = match p {
            pred::SGT | pred::SGE | pred::SLT | pred::SLE if a1.max(b1) > all >> 1 => return None,
            pred::SGT => pred::IUGT,
            pred::SGE => pred::IUGE,
            pred::SLT => pred::IULT,
            pred::SLE => pred::IULE,
            p => p,
        };
        match p {
            pred::EQ | pred::NE if a1 < b0 || b1 < a0 => Some(p == pred::NE),
            pred::IULT | pred::IUGE if a1 < b0 => Some(p == pred::IULT),
            pred::IULT | pred::IUGE if a0 >= b1 => Some(p == pred::IUGE),
            pred::IULE | pred::IUGT if a1 <= b0 => Some(p == pred::IULE),
            pred::IULE | pred::IUGT if a0 > b1 => Some(p == pred::IUGT),
            _ => None,
        }
    }

    /// How many blocks of outputs went to where what they hand on was made.
    pub(super) fn lean_outputs_home(&mut self) -> usize {
        if !self.funcs.iter().any(|f| f.name.starts_with("dx.op.storeVertexOutput")) {
            return 0;
        }
        let mut moved = 0;
        // (One after the other: where one block of them went, the next is not held up by it.)
        while let Some((x, home, anew)) = self.lean_outputs_to_move() {
            self.lean_move_outputs(x, &home, &anew);
            moved += 1;
        }
        moved
    }

    /// Whether `i` hands on a part of a vertex or of a triangle, or its corners.
    fn lean_hands_on(&self, i: u32) -> bool {
        matches!(self.lean_code(i), Some(169 | 171 | 172))
    }

    /// A block that does nothing but hand something on, where that may go, and what has to be worked out anew there, in order.
    fn lean_outputs_to_move(&self) -> Option<(usize, Home, Vec<u32>)> {
        let effects = self.lean_effects();
        let tree = self.dominator_tree();
        let behind = self.ways_meet(&tree);
        let mut block = vec![usize::MAX; self.insts.len()];
        for &b in &tree.order {
            self.blocks[b].phis.iter().chain(&self.blocks[b].body).for_each(|&i| block[i as usize] = b);
        }
        for &x in &tree.order {
            let &[asks] = &tree.preds[x][..] else { continue };
            let Some(Term::CondBr(c, yes, no)) = self.blocks[asks].term else { continue };
            let Block { phis, body, term: Some(Term::Br(_)) } = &self.blocks[x] else { continue };
            let only = body.iter().all(|&i| self.lean_hands_on(i) || self.lean_class(&effects, i) == Effect::Pure);
            if yes == no || !phis.is_empty() || !only || !body.iter().any(|&i| self.lean_hands_on(i)) || self.lean_asked_outside(x, &tree.order) {
                continue;
            }
            let mut first = asks;
            while first != 0 {
                first = tree.idom[first];
                let Some(Term::CondBr(d, t, f)) = self.blocks[first].term else { continue };
                let same = d == c;
                if t == f || !same && self.lean_bool_not(c) != Some(d) && self.lean_bool_not(d) != Some(c) {
                    continue;
                }
                let side = if same == (x == yes) { t } else { f };
                let Some(home) = self.lean_home(first, side, asks, &tree, &behind) else { continue };
                if self.lean_written_between(body, &home.between, &effects) {
                    continue;
                }
                let mut anew = Vec::new();
                let mut fits = true;
                for &i in body {
                    for_each_operand(&self.insts[i as usize].op, |v| {
                        fits = fits && (matches!(v, V::Inst(i) if block[i as usize] == x) || self.lean_is_at_home(v, &home, &tree, &effects, &block, &mut anew));
                    });
                }
                if fits {
                    return Some((x, home, anew));
                }
            }
        }
        None
    }

    /// Whether another block takes a value that `x` makes.
    fn lean_asked_outside(&self, x: usize, order: &[usize]) -> bool {
        let own: HashSet<u32> = self.blocks[x].body.iter().copied().collect();
        let mut asked = false;
        let mut ask = |v: V| asked |= matches!(v, V::Inst(i) if own.contains(&i));
        for &b in order.iter().filter(|&&b| b != x) {
            self.blocks[b].phis.iter().chain(&self.blocks[b].body).for_each(|&i| for_each_operand(&self.insts[i as usize].op, &mut ask));
            if let Some(Term::CondBr(c, ..)) = self.blocks[b].term {
                ask(c);
            }
        }
        asked
    }

    /// The end of the side `side` of `first`'s branch, where a thread that takes it comes by once for each time it then comes to `asks`, and no other does.
    fn lean_home(&self, first: usize, side: usize, asks: usize, tree: &Tree, behind: &[usize]) -> Option<Home> {
        let meet = behind[first];
        if meet >= self.blocks.len() || side == meet || tree.preds[side][..] != [first] || !dominates(&tree.idom, meet, asks) {
            return None;
        }
        let mut ends = tree.preds[meet].iter().copied().filter(|&p| dominates(&tree.idom, side, p));
        let (Some(end), None) = (ends.next(), ends.next()) else { return None };
        if !matches!(self.blocks[end].term, Some(Term::Br(_))) {
            return None;
        }
        // Every way from where the sides meet goes to the second question,
        let mut on = meet;
        while on != asks {
            if on >= self.blocks.len() {
                return None;
            }
            on = behind[on];
        }
        // comes neither to the first one nor to the meeting place again before that,
        let mut between = Vec::new();
        let mut open = vec![meet];
        while let Some(b) = open.pop() {
            if between.contains(&b) {
                continue;
            }
            between.push(b);
            if b != asks {
                let next = successors(self.blocks[b].term);
                if next.iter().any(|&b| b == meet || b == first) {
                    return None;
                }
                open.extend(next.iter());
            }
        }
        // and the second is not asked again before the first is.
        let (mut open, mut been) = (successors(self.blocks[asks].term).to_vec(), HashSet::new());
        while let Some(b) = open.pop() {
            if b == asks {
                return None;
            }
            if b != meet && been.insert(b) {
                open.extend(successors(self.blocks[b].term).iter());
            }
        }
        Some(Home { end, meet, between })
    }

    /// Whether one of the blocks `between` may hand on what a line of `body` does, or says how much there is of it.
    fn lean_written_between(&self, body: &[u32], between: &[usize], effects: &[Effect]) -> bool {
        // (The output, its row and its column.)
        let place = |i: u32| match &self.insts[i as usize].op {
            Op::Call(_, args) if args.len() > 4 => [1, 2, 3].map(|n| self.int_value(args[n])),
            _ => [None; 3],
        };
        between.iter().flat_map(|&b| &self.blocks[b].body).filter(|&&i| self.lean_class(effects, i) == Effect::Writes).any(|&i| {
            let code = self.lean_code(i);
            code == Some(168)
                || body.iter().any(|&own| {
                    let apart = || place(own).into_iter().zip(place(i)).any(|(a, b)| a.is_some() && b.is_some() && a != b);
                    self.lean_hands_on(own) && self.lean_code(own) == code && (code == Some(169) || !apart())
                })
        })
    }

    /// Whether `v` is there at the end of `home`, or can be worked out there of what is (`anew`).
    fn lean_is_at_home(&self, v: V, home: &Home, tree: &Tree, effects: &[Effect], block: &[usize], anew: &mut Vec<u32>) -> bool {
        let V::Inst(i) = v else { return true };
        let b = block[i as usize];
        if anew.contains(&i) || dominates(&tree.idom, b, home.end) {
            return true;
        }
        let op = &self.insts[i as usize].op;
        if let Op::Phi(ways) = op {
            // (What is joined where the sides meet is there as this side has it.)
            return b == home.meet && ways.iter().any(|w| w.1 == home.end);
        }
        let mut fits = self.lean_class(effects, i) == Effect::Pure && anew.len() < ANEW;
        for_each_operand(op, |v| fits = fits && self.lean_is_at_home(v, home, tree, effects, block, anew));
        if fits {
            anew.push(i);
        }
        fits
    }

    fn lean_move_outputs(&mut self, x: usize, home: &Home, anew: &[u32]) {
        let mut there: HashMap<V, V> = HashMap::new();
        for &p in &self.blocks[home.meet].phis {
            if let Op::Phi(ways) = &self.insts[p as usize].op
                && let Some(way) = ways.iter().find(|w| w.1 == home.end)
            {
                there.insert(V::Inst(p), way.0);
            }
        }
        let here = |there: &HashMap<V, V>, op: &mut Op| map_operands(op, |v| if let Some(&is) = there.get(v) { *v = is });
        for &i in anew {
            let (ty, mut op) = (self.insts[i as usize].ty, self.insts[i as usize].op.clone());
            here(&there, &mut op);
            let made = self.push(home.end, ty, op);
            there.insert(V::Inst(i), made);
        }
        let body = std::mem::take(&mut self.blocks[x].body);
        for &i in &body {
            here(&there, &mut self.insts[i as usize].op);
        }
        self.blocks[home.end].body.extend(body);
    }
}

#[cfg(test)]
mod tests;
