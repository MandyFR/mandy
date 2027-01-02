//! A program that reads every row of a small table and then picks one of them by its number reads that row.
//!
//! The console loads a table of a material's colours into registers and has an instruction that takes one of them by a number each lane works out. There is
//! none on a PC: the rows became as many reads, and as many questions for each number that is taken of them. But the rows lie one behind the other, so the
//! place of the one that is wanted is known. It is worked out as the places of all of them were, with the lane's number where theirs stood, and no row is
//! read that was not read before.

use super::super::super::map_operands;
use super::*;

/// A table of fewer rows stays as it is: a read at a place of each lane's own is dearer than one at the same for all.
const ROWS: usize = 4;
/// How far back from what is picked a row's read is looked for.
const DEEP: u32 = 8;
/// And how far back from there all rows are followed: a place is a sum, looked at whether it went over, and bounded.
const FAR: u32 = 20;

/// `number == k ? rows[k] : .. : rows[other]`.
struct Picked {
    number: V,
    rows: Vec<V>,
    /// Which row any number has that is none of a row.
    other: usize,
}

/// What the rows are made one of.
struct Weave<'a> {
    b: usize,
    /// The lane's number, and that times what was asked for already.
    number: V,
    steps: HashMap<u32, V>,
    done: HashMap<Vec<V>, V>,
    /// How many reads it took.
    reads: usize,
    effects: &'a [Effect],
}

impl Module {
    /// The number and the row's that `c` asks for.
    fn lean_asks_row(&self, c: V) -> Option<(V, usize)> {
        let &Op::Cmp(pred::EQ, a, b) = self.lean_op_of(c)? else { return None };
        let (number, row) = match (self.lean_int_k(a), self.lean_int_k(b)) {
            (None, Some((32, k))) => (a, k),
            (Some((32, k)), None) => (b, k),
            _ => return None,
        };
        Some((number, usize::try_from(row).ok().filter(|&row| row < 64)?))
    }

    /// What a chain of choices by one number that ends in `i` picks from.
    fn lean_picked(&self, i: u32) -> Option<Picked> {
        let mut rows = BTreeMap::new();
        let (mut at, mut number) = (V::Inst(i), None);
        while let Some(&Op::Select(c, yes, no)) = self.lean_op_of(at)
            && let Some((of, row)) = self.lean_asks_row(c)
            && *number.get_or_insert(of) == of
        {
            // (Asked twice, the first answer counts.)
            rows.entry(row).or_insert(yes);
            at = no;
        }
        let number = number?;
        // The row that is missing is the one in the end.
        let other = (0..).find(|row| !rows.contains_key(row))?;
        rows.insert(other, at);
        let last = *rows.keys().next_back()?;
        (last + 1 == rows.len() && last + 1 >= ROWS).then(|| Picked { number, rows: rows.into_values().collect(), other })
    }

    /// Whether all that is made of `read` ends in a choice by `number`.
    fn lean_only_picked_from(&self, read: u32, number: V, readers: &[Vec<u32>], asked: &[bool]) -> bool {
        let (mut open, mut been) = (vec![read], HashSet::new());
        while let Some(i) = open.pop() {
            for &r in &readers[i as usize] {
                if !been.insert(r) {
                    continue;
                }
                match &self.insts[r as usize].op {
                    &Op::Select(c, yes, no) if c != V::Inst(i) && yes != no && self.lean_asks_row(c).is_some_and(|a| a.0 == number) => {}
                    Op::Extract(..) | Op::Cast(..) | Op::Bin(..) if been.len() < 64 && !asked[r as usize] => open.push(r),
                    _ => return false,
                }
            }
        }
        true
    }

    /// The reads that `v` is made of, near by.
    fn lean_reads_of(&self, v: V, depth: u32, out: &mut Vec<u32>) {
        let (V::Inst(i), Some(depth)) = (v, depth.checked_sub(1)) else { return };
        if matches!(self.lean_code(i), Some(68 | 139)) {
            out.push(i);
        } else if matches!(self.insts[i as usize].op, Op::Extract(..) | Op::Cast(..) | Op::Bin(..)) {
            for_each_operand(&self.insts[i as usize].op, |v| self.lean_reads_of(v, depth, out));
        }
    }

    /// Whether there is anything new; what it replaces is dead then.
    pub(super) fn lean_read_one_row(&mut self) -> bool {
        let mut readers = vec![Vec::new(); self.insts.len()];
        let mut asked = vec![false; self.insts.len()];
        for block in &self.blocks {
            for &i in block.phis.iter().chain(&block.body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(x) = v {
                        readers[x as usize].push(i);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = block.term {
                asked[c as usize] = true;
            }
        }
        // The last choice of each chain, whose reads go if it does.
        let mut chains: HashMap<u32, Picked> = HashMap::new();
        let mut gone: HashMap<(u32, V), bool> = HashMap::new();
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            let Some(picked) = matches!(self.insts[i as usize].op, Op::Select(..)).then(|| self.lean_picked(i)).flatten() else { continue };
            let inside = readers[i as usize].iter().any(|&r| {
                matches!(self.insts[r as usize].op, Op::Select(c, _, no) if no == V::Inst(i) && self.lean_asks_row(c).is_some_and(|a| a.0 == picked.number))
            });
            let mut reads = Vec::new();
            picked.rows.iter().for_each(|&row| self.lean_reads_of(row, DEEP, &mut reads));
            reads.sort_unstable();
            reads.dedup();
            let goes = |&read: &u32| *gone.entry((read, picked.number)).or_insert_with(|| self.lean_only_picked_from(read, picked.number, &readers, &asked));
            if !inside && reads.len() >= ROWS && reads.iter().all(goes) {
                chains.insert(i, picked);
            }
        }
        if chains.is_empty() {
            return false;
        }
        let effects = self.lean_effects();
        let before = self.insts.len();
        let mut repl = vec![None; before];
        for b in 0..self.blocks.len() {
            for i in std::mem::take(&mut self.blocks[b].body) {
                repl[i as usize] = chains.get(&i).and_then(|picked| self.lean_pick(b, picked, &effects));
                self.blocks[b].body.push(i);
            }
        }
        repl.resize(self.insts.len(), None);
        self.lean_rewrite_values(&repl);
        // (What was begun and came to nothing is dead, and goes as well.)
        self.insts.len() != before
    }

    /// The row that is `picked`, read at the end of block `b`.
    fn lean_pick(&mut self, b: usize, picked: &Picked, effects: &[Effect]) -> Option<V> {
        let last = self.i32(picked.rows.len() as u32 - 1);
        let number = if self.lean_row_at_most(picked.number) < picked.rows.len() as u64 {
            picked.number
        } else {
            let (within, other) = (self.cmp(b, pred::IULE, picked.number, last), self.i32(picked.other as u32));
            self.select(b, within, picked.number, other)
        };
        let mut weave = Weave { b, number, steps: HashMap::new(), done: HashMap::new(), reads: 0, effects };
        let row = self.lean_one_of_rows(&picked.rows, &mut weave, FAR)?;
        (weave.reads > 0).then_some(row)
    }

    /// The most that a row's number can be: `x > k ? k : x` among others.
    fn lean_row_at_most(&self, number: V) -> u64 {
        if let Some(&Op::Select(c, yes, no)) = self.lean_op_of(number)
            && let Some(&Op::Cmp(p, a, b)) = self.lean_op_of(c)
            && let Some((32, k)) = self.lean_int_k(yes)
            && (matches!(p, pred::IULT | pred::IULE) && (a, b) == (yes, no) || matches!(p, pred::IUGT | pred::IUGE) && (a, b) == (no, yes))
        {
            return k;
        }
        self.lean_unsigned_max(number, 32, 6)
    }

    /// What all of `rows` are a fixed way behind, and how far.
    fn lean_offsets(&self, rows: &[V]) -> Option<(V, Vec<u32>)> {
        if self.lean_int_bits(self.type_of(rows[0])) != Some(32) {
            return None;
        }
        let split = |v: V| self.lean_split_add_sub_k(32, v).unwrap_or((v, 0));
        let base = split(rows[0]).0;
        let offsets = rows.iter().map(|&v| Some(split(v)).filter(|s| s.0 == base).map(|s| s.1 as u32)).collect::<Option<_>>()?;
        Some((base, offsets))
    }

    /// `rows[number]`: what all of them are, or what is made like them of the same of their parts.
    fn lean_one_of_rows(&mut self, rows: &[V], weave: &mut Weave, depth: u32) -> Option<V> {
        let first = rows[0];
        if rows.iter().all(|&v| v == first) {
            return Some(first);
        }
        if let Some(&v) = weave.done.get(rows) {
            return Some(v);
        }
        let depth = depth.checked_sub(1)?;
        let made = if let Some((32, k)) = self.lean_int_k(first) {
            let step = (self.lean_int_k(rows[1])?.1 as u32).wrapping_sub(k as u32);
            for (n, &row) in rows.iter().enumerate() {
                let is = self.lean_int_k(row)?.1 as u32;
                (is == (k as u32).wrapping_add(step.wrapping_mul(n as u32))).then_some(())?;
            }
            let times = match weave.steps.get(&step) {
                Some(&v) => v,
                None => {
                    let v = if step.is_power_of_two() {
                        let by = self.i32(step.trailing_zeros());
                        self.bin(weave.b, Bin::Shl, weave.number, by)
                    } else {
                        let by = self.i32(step);
                        self.bin(weave.b, Bin::Mul, weave.number, by)
                    };
                    *weave.steps.entry(step).or_insert(v)
                }
            };
            self.bin(weave.b, Bin::Add, times, first)
        } else if let Some((base, offsets)) = self.lean_offsets(rows) {
            // (The first row's may be none.)
            let offsets: Vec<V> = offsets.into_iter().map(|k| self.i32(k)).collect();
            let offset = self.lean_one_of_rows(&offsets, weave, depth)?;
            self.bin(weave.b, Bin::Add, base, offset)
        } else {
            let all: Vec<u32> = rows.iter().map(|&v| if let V::Inst(i) = v { Some(i) } else { None }).collect::<Option<_>>()?;
            let kind = self.form(all[0], |_| V::Global(0))?;
            let reads = matches!(self.lean_code(all[0]), Some(68 | 139));
            if reads && !matches!(self.insts[all[0] as usize].op, Op::Call(_, ref args) if self.read_only_view(args[1])) {
                return None;
            }
            if !reads && self.lean_class(weave.effects, all[0]) != Effect::Pure || all.iter().any(|&i| self.form(i, |_| V::Global(0)).as_ref() != Some(&kind)) {
                return None;
            }
            let parts: Vec<Vec<V>> = all.iter().map(|&i| self.operands(i)).collect();
            let mut one = Vec::with_capacity(parts[0].len());
            for n in 0..parts[0].len() {
                let of: Vec<V> = parts.iter().map(|p| p[n]).collect();
                let same = of.iter().all(|&v| v == of[0]);
                if !same && !matches!(self.insts[all[0] as usize].op, Op::Extract(..)) && !self.may_differ(all[0], n) {
                    return None;
                }
                one.push(self.lean_one_of_rows(&of, weave, depth)?);
            }
            weave.reads += usize::from(reads);
            let (ty, mut op) = (self.insts[all[0] as usize].ty, self.insts[all[0] as usize].op.clone());
            let mut next = one.into_iter();
            map_operands(&mut op, |v| *v = next.next().expect("as many operands"));
            self.push(weave.b, ty, op)
        };
        weave.done.insert(rows.to_vec(), made);
        Some(made)
    }
}

#[cfg(test)]
mod tests;
