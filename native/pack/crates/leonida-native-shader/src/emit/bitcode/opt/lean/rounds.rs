//! Of a mesh program that goes round several times in one thread ([`Module::lean_fold_mesh`]): what each round would read and work out alike stands in front
//! of the first.
//!
//! A group of 128 threads is one of 32 that go four times round the whole program. What the group reads for all of its vertices (which instance and which
//! part of the mesh it draws, how many vertices that has, where they lie) each round read again, and one read there waits for the one before: the number
//! in the first says where the second is. Nothing in such a program writes to memory, so every round read the same.
//!
//! It goes in front only where the first lane comes to it in the first round for certain: so no group reads what it did not read before. That is what
//! all lanes run; the side of a branch that lane takes, by its number 0; and a branch on a value the whole group has alike, with both of its sides, where
//! nothing else stands in them. Where something does, the same is asked in front of the rounds as well, and each side's reads for the whole group stand
//! behind that. Where a group may have no vertex at all, whether it has one is asked in front too, and the first lane's way goes on behind that.
//!
//! What only works something out and would wait in a register in the place of nothing stays in the rounds.

use super::super::super::{TypeDef, map_operands};
use super::super::int_bin;
use super::*;

/// The loop of rounds, as [`Module::lean_fold_mesh`] makes it.
pub(super) struct Rounds {
    /// The last block in front of it, its head, its last block.
    pub before: usize,
    /// Where that leads: the head, or the end of what stands in front only for a group that has something ([`Guard`]).
    pub after: usize,
    pub head: usize,
    pub last: usize,
    /// The first block of what each round runs.
    pub entry: usize,
    /// The lane's own number, in front of the loop, and the thread's in this round. Both are 0 in the first lane's first round.
    pub lane: V,
    pub thread: V,
    /// How many threads the group had.
    pub threads: u32,
}

/// A question about the group that stands in front of the rounds, as no lane comes further where it has nothing.
struct Guard {
    /// The block in the rounds that asks each thread, the side the group's threads go to, and where that ends.
    asks: usize,
    side: usize,
    meet: usize,
    /// In front: the block that asks, the first behind it, and the one both ways lead to.
    from: usize,
    first: usize,
    to: usize,
    /// The blocks between those two that all its ways come through, in order.
    spine: Vec<usize>,
}

/// What stands in front of the loop.
struct Front {
    /// Per instruction: it is there, and one value for the whole group.
    ahead: Vec<bool>,
    /// Per block: it is there.
    blocks: Vec<bool>,
    /// What has gone there, in order.
    moved: Vec<u32>,
    /// The branches whose sides' reads have gone without them, and how many reads those were.
    parted: HashSet<usize>,
    reads: usize,
    /// The question the way goes on behind now, and the numbers that are more than nought there.
    guard: Option<Guard>,
    some: Vec<V>,
}

impl Front {
    fn has(&self, v: V) -> bool {
        !matches!(v, V::Inst(i) if !self.ahead[i as usize])
    }
}

impl Module {
    /// How many instructions went in front of the rounds.
    pub(super) fn lean_ahead_of_rounds(&mut self, mut rounds: Rounds) -> usize {
        self.lean_whole_thread(&rounds);
        let effects = self.lean_effects();
        let mut front = Front {
            ahead: vec![false; self.insts.len()],
            blocks: vec![false; self.blocks.len()],
            moved: Vec::new(),
            parted: HashSet::new(),
            reads: 0,
            guard: None,
            some: Vec::new(),
        };
        front.blocks[0] = true;
        for &i in &self.blocks[0].body {
            front.ahead[i as usize] = V::Inst(i) != rounds.lane;
        }
        while self.lean_go_ahead(&mut rounds, &mut front, &effects) {}
        self.lean_close_guard(&mut rounds, &mut front, &effects);
        if front.reads > 0 {
            self.lean_drop_dead();
        }
        let gone = front.moved.len() + front.reads;
        self.lean_stay_in_rounds(&rounds, &front);
        gone
    }

    /// The ten bits a thread's number has on the console are all it can have here. (They are what its wave and its lane there are joined to: `fields.rs`.)
    fn lean_whole_thread(&mut self, rounds: &Rounds) {
        let whole = |k: V| self.lean_int_k(k).is_some_and(|k| u64::from(rounds.threads - 1) & !k.1 == 0);
        let mut repl = vec![None; self.insts.len()];
        for &i in self.blocks.iter().flat_map(|b| &b.body) {
            if let Op::Bin(Bin::And, a, b) = self.insts[i as usize].op
                && (a == rounds.thread && whole(b) || b == rounds.thread && whole(a))
            {
                repl[i as usize] = Some(rounds.thread);
            }
        }
        if repl.iter().any(Option::is_some) {
            self.lean_rewrite_values(&repl);
        }
    }

    /// Whether `i` gives the whole group one value wherever it stands, of operands that do: it computes, it reads memory (nothing here writes any), or it asks
    /// the first lane for what all have.
    fn lean_is_steady(&self, effects: &[Effect], i: u32) -> bool {
        match self.lean_class(effects, i) {
            Effect::Pure | Effect::Reads => !matches!(self.insts[i as usize].op, Op::Phi(_)),
            Effect::Lanes => self.lean_code(i) == Some(118),
            Effect::Writes => false,
        }
    }

    /// Goes the way the first lane takes in the first round, and sends ahead what stands on it. Whether a branch went with both of its sides: then the blocks are
    /// others, and it is to be gone once more.
    fn lean_go_ahead(&mut self, rounds: &mut Rounds, front: &mut Front, effects: &[Effect]) -> bool {
        let tree = self.dominator_tree();
        let behind = self.ways_meet(&tree);
        let mut been = vec![false; self.blocks.len()];
        let mut b = rounds.entry;
        // (Gone once more behind a guard, what stands above its question has nothing left to give.)
        let mut above = front.guard.is_some();
        while b < been.len() && b != rounds.last && b != rounds.head && !std::mem::replace(&mut been[b], true) {
            if front.guard.as_ref().is_some_and(|g| g.meet == b) {
                self.lean_close_guard(rounds, front, effects);
            }
            if let Some(g) = front.guard.as_ref().filter(|g| g.asks == b) {
                (b, above) = (g.side, false);
                continue;
            }
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut stays = Vec::with_capacity(body.len());
            for i in body {
                let mut all = self.lean_is_steady(effects, i) && !above;
                for_each_operand(&self.insts[i as usize].op, |v| all &= front.has(v));
                if all {
                    front.ahead[i as usize] = true;
                    front.moved.push(i);
                    self.blocks[rounds.before].body.push(i);
                } else {
                    stays.push(i);
                }
            }
            self.blocks[b].body = stays;
            b = match self.blocks[b].term {
                Some(Term::Br(to)) => to,
                Some(Term::CondBr(c, ..)) if front.has(c) && above => behind[b],
                Some(Term::CondBr(c, yes, no)) if front.has(c) => {
                    if yes != no
                        && let Some(sides) = self.lean_steady_sides(b, behind[b], rounds, front, effects, &tree.preds)
                    {
                        self.lean_send_branch(b, behind[b], &sides, rounds, front);
                        return true;
                    }
                    if yes != no && front.parted.insert(b) && self.lean_send_reads(b, behind[b], rounds, front, effects, &tree.preds) {
                        return true;
                    }
                    behind[b]
                }
                Some(Term::CondBr(c, yes, no)) => match self.lean_first_lane_has(c, rounds, front, 6) {
                    Some(0) => no,
                    Some(_) => yes,
                    None => match self.lean_goes_on_with_any(c, [yes, no], rounds, front) {
                        Some((count, side)) if tree.preds[side].len() == 1 && side != behind[b] && front.guard.is_none() && front.parted.insert(b) => {
                            self.lean_open_guard([b, side, behind[b]], count, rounds, front);
                            side
                        }
                        _ => behind[b],
                    },
                },
                _ => return false,
            };
        }
        false
    }

    /// The blocks between the branch of `b` and `meet`, in order, where nothing stands in them that is not one for the whole group: nor in the joins of `meet`.
    fn lean_steady_sides(&self, b: usize, meet: usize, rounds: &Rounds, front: &Front, effects: &[Effect], preds: &[Vec<usize>]) -> Option<Vec<usize>> {
        let outside = |x: usize| x == rounds.last || x == rounds.head || x == b || x >= self.blocks.len();
        if outside(meet) {
            return None;
        }
        // (Each block behind all that lead to it: then no loop is among them.)
        let (mut sides, mut made) = (Vec::new(), HashSet::new());
        let mut open: Vec<usize> = successors(self.blocks[b].term).to_vec();
        let has = |v: V, made: &HashSet<u32>| front.has(v) || matches!(v, V::Inst(i) if made.contains(&i));
        while let Some(at) = open.iter().position(|&x| x == meet || preds[x].iter().all(|p| *p == b || sides.contains(p))) {
            let x = open.swap_remove(at);
            if x == meet || sides.contains(&x) {
                continue;
            }
            if outside(x) || successors(self.blocks[x].term).is_empty() {
                return None;
            }
            for &i in self.blocks[x].phis.iter().chain(&self.blocks[x].body) {
                let mut all = self.blocks[x].phis.contains(&i) || self.lean_is_steady(effects, i);
                for_each_operand(&self.insts[i as usize].op, |v| all &= has(v, &made));
                if !all {
                    return None;
                }
                made.insert(i);
            }
            if let Some(Term::CondBr(c, ..)) = self.blocks[x].term
                && !has(c, &made)
            {
                return None;
            }
            sides.push(x);
            open.extend(successors(self.blocks[x].term).iter());
        }
        let mut whole = open.is_empty() && preds[meet].iter().all(|p| *p == b || sides.contains(p));
        for &i in &self.blocks[meet].phis {
            for_each_operand(&self.insts[i as usize].op, |v| whole &= has(v, &made));
        }
        whole.then_some(sides)
    }

    /// The branch of `b` goes in front of the rounds with its `sides`, and what is joined in `meet` behind them.
    fn lean_send_branch(&mut self, b: usize, meet: usize, sides: &[usize], rounds: &mut Rounds, front: &mut Front) {
        let (from, to) = (rounds.before, self.new_block());
        front.blocks.push(true);
        let onto = |x: usize| if x == meet { to } else { x };
        let Some(Term::CondBr(c, yes, no)) = self.blocks[b].term.replace(Term::Br(meet)) else { unreachable!("a branch") };
        self.blocks[from].term = Some(Term::CondBr(c, onto(yes), onto(no)));
        let joins = std::mem::take(&mut self.blocks[meet].phis);
        for &x in sides {
            front.blocks[x] = true;
            self.blocks[x].term = match self.blocks[x].term {
                Some(Term::Br(t)) => Some(Term::Br(onto(t))),
                Some(Term::CondBr(c, t, f)) => Some(Term::CondBr(c, onto(t), onto(f))),
                term => term,
            };
            for &i in self.blocks[x].phis.iter().chain(&self.blocks[x].body) {
                front.ahead[i as usize] = true;
            }
        }
        let here = sides.iter().flat_map(|&x| self.blocks[x].phis.clone()).chain(joins.iter().copied()).collect::<Vec<_>>();
        for i in here {
            front.ahead[i as usize] = true;
            if let Op::Phi(ways) = &mut self.insts[i as usize].op {
                ways.iter_mut().filter(|w| w.1 == b).for_each(|w| w.1 = from);
            }
        }
        self.blocks[to].phis = joins;
        self.lean_leads_on(from, to, rounds, front);
    }

    fn lean_reads_memory(&self, effects: &[Effect], i: u32) -> bool {
        self.lean_class(effects, i) == Effect::Reads || self.lean_code(i) == Some(59)
    }

    /// Whether `i` gives a number, which can be joined, and no view nor the parts of a read.
    fn lean_is_number(&self, i: u32) -> bool {
        matches!(self.types[self.insts[i as usize].ty.0 as usize], TypeDef::Int(_) | TypeDef::Float)
    }

    /// What one side of the branch of `b` reads for the whole group, with what each place is made of and what is taken of the read: of the blocks that
    /// begin with `side` and follow without another way in or out.
    fn lean_reads_of_side(
        &self,
        side: usize,
        [b, meet]: [usize; 2],
        rounds: &Rounds,
        front: &Front,
        effects: &[Effect],
        preds: &[Vec<usize>],
        users: &[Vec<u32>],
    ) -> Vec<u32> {
        let is_read = |i: u32| self.lean_reads_memory(effects, i);
        // (A read stays if not all of it is taken here: what it gives cannot be joined, its parts can. And what is made of it stays then.)
        let mut stays = HashSet::new();
        let (mut lines, mut made);
        loop {
            (lines, made) = (Vec::new(), HashSet::new());
            let mut x = side;
            while x < preds.len() && ![b, meet, rounds.head, rounds.last].contains(&x) && preds[x].len() == 1 {
                for &i in &self.blocks[x].body {
                    let mut all = self.lean_is_steady(effects, i) && !stays.contains(&i);
                    for_each_operand(&self.insts[i as usize].op, |v| all &= front.has(v) || matches!(v, V::Inst(v) if made.contains(&v)));
                    if all {
                        made.insert(i);
                        lines.push(i);
                    }
                }
                let Some(Term::Br(to)) = self.blocks[x].term else { break };
                x = to;
            }
            let whole =
                |i: u32| users[i as usize].iter().all(|u| made.contains(u) && matches!(self.insts[*u as usize].op, Op::Extract(..))) || self.lean_is_number(i);
            let before = stays.len();
            stays.extend(lines.iter().copied().filter(|&i| is_read(i) && !whole(i)));
            if stays.len() == before {
                break;
            }
        }
        let mut wanted = HashSet::new();
        for &i in lines.iter().rev() {
            let part = matches!(self.insts[i as usize].op, Op::Extract(V::Inst(of), _) if is_read(of)) || is_read(i) && self.lean_is_number(i);
            if part || wanted.contains(&i) {
                wanted.insert(i);
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(v) = v
                        && made.contains(&v)
                    {
                        wanted.insert(v);
                    }
                });
            }
        }
        lines.retain(|i| wanted.contains(i));
        lines
    }

    /// The same is asked in front of the rounds as at the end of `b`, and what each side reads for the whole group is read there; the branch stays, with the rest
    /// of its sides. Whether there was anything to read.
    fn lean_send_reads(&mut self, b: usize, meet: usize, rounds: &mut Rounds, front: &mut Front, effects: &[Effect], preds: &[Vec<usize>]) -> bool {
        let Some(Term::CondBr(c, yes, no)) = self.blocks[b].term else { return false };
        let mut users = vec![Vec::new(); self.insts.len()];
        for &i in self.blocks.iter().flat_map(|b| b.phis.iter().chain(&b.body)) {
            for_each_operand(&self.insts[i as usize].op, |v| {
                if let V::Inst(v) = v {
                    users[v as usize].push(i);
                }
            });
        }
        let sides = [yes, no].map(|side| self.lean_reads_of_side(side, [b, meet], rounds, front, effects, preds, &users));
        if sides.iter().all(Vec::is_empty) {
            return false;
        }
        let from = rounds.before;
        let to = self.new_block();
        // (A side that reads nothing leads on.)
        let ahead = sides.each_ref().map(|lines| if lines.is_empty() { None } else { Some(self.new_block()) });
        front.blocks.resize(self.blocks.len(), true);
        self.blocks[from].term = Some(Term::CondBr(c, ahead[0].unwrap_or(to), ahead[1].unwrap_or(to)));
        let mut repl = vec![None; self.insts.len()];
        for n in 0..2 {
            let Some(block) = ahead[n] else { continue };
            self.blocks[block].term = Some(Term::Br(to));
            let other = ahead[1 - n].unwrap_or(from);
            let mut copies: HashMap<u32, V> = HashMap::new();
            for &i in &sides[n] {
                let (ty, mut op) = (self.insts[i as usize].ty, self.insts[i as usize].op.clone());
                map_operands(&mut op, |v| {
                    if let V::Inst(x) = *v
                        && let Some(&copy) = copies.get(&x)
                    {
                        *v = copy;
                    }
                });
                front.reads += usize::from(self.lean_reads_memory(effects, i));
                let copy = self.push(block, ty, op);
                copies.insert(i, copy);
            }
            // (A view is none that can be joined: it is opened in the rounds as well, where somebody reads another place of it there.)
            let mut opened: HashSet<u32> = HashSet::new();
            let wanted = |i: u32, opened: &HashSet<u32>| users[i as usize].iter().any(|u| !copies.contains_key(u) || opened.contains(u));
            for &i in sides[n].iter().rev() {
                if !self.lean_is_number(i) && wanted(i, &opened) {
                    opened.insert(i);
                }
            }
            for &i in &sides[n] {
                // (A number nobody reads but what went is not wanted.)
                let ty = self.insts[i as usize].ty;
                if self.lean_is_number(i) && wanted(i, &opened) {
                    let (joined, nothing) = (self.phi(to, ty), self.undef(ty));
                    self.set_phi(joined, vec![(copies[&i], block), (nothing, other)]);
                    repl[i as usize] = Some(joined);
                }
            }
        }
        self.lean_leads_on(from, to, rounds, front);
        repl.resize(self.insts.len(), None);
        self.lean_rewrite_values(&repl);
        front.ahead.resize(self.insts.len(), true);
        true
    }

    /// The front ends with block `to` now, and no more with `from`.
    fn lean_leads_on(&mut self, from: usize, to: usize, rounds: &mut Rounds, front: &mut Front) {
        self.blocks[to].term = Some(Term::Br(rounds.after));
        for i in self.blocks[rounds.after].phis.clone() {
            if let Op::Phi(ways) = &mut self.insts[i as usize].op {
                ways.iter_mut().filter(|w| w.1 == from).for_each(|w| w.1 = to);
            }
        }
        rounds.before = to;
        if let Some(guard) = &mut front.guard {
            guard.spine.push(to);
        }
    }

    /// Where `c` asks whether the thread is one of a number the whole group has: that number, and the side the thread goes to if it is. One goes there where the
    /// number is more than nought, and then the first does.
    fn lean_goes_on_with_any(&self, c: V, [yes, no]: [usize; 2], rounds: &Rounds, front: &Front) -> Option<(V, usize)> {
        let &Op::Cmp(p, a, b) = self.lean_op_of(c)? else { return None };
        let (count, side) = match p {
            pred::IULT if a == rounds.thread => (b, yes),
            pred::IUGT if b == rounds.thread => (a, yes),
            pred::IUGE if a == rounds.thread => (b, no),
            pred::IULE if b == rounds.thread => (a, no),
            _ => return None,
        };
        (yes != no && front.has(count) && self.lean_int_bits(self.type_of(count)) == Some(32)).then_some((count, side))
    }

    /// From here on what goes in front stands behind the question whether `count` is more than nought.
    fn lean_open_guard(&mut self, [asks, side, meet]: [usize; 3], count: V, rounds: &mut Rounds, front: &mut Front) {
        let (from, first, to) = (rounds.before, self.new_block(), self.new_block());
        front.blocks.resize(self.blocks.len(), true);
        let zero = self.i32(0);
        let some = self.cmp(from, pred::NE, count, zero);
        front.ahead.resize(self.insts.len(), true);
        self.blocks[from].term = Some(Term::CondBr(some, first, to));
        self.blocks[first].term = Some(Term::Br(to));
        self.lean_leads_on(from, to, rounds, front);
        (rounds.before, rounds.after) = (first, to);
        front.some.push(count);
        front.guard = Some(Guard { asks, side, meet, from, first, to, spine: vec![first] });
    }

    /// What was read behind the guard is joined with nothing for a group that has nothing, and the front goes on for every group. Only the reads stay there, with
    /// what their places are made of: what else is worked out goes back to the side it came from, and a view is opened there as well, for none can be joined.
    fn lean_close_guard(&mut self, rounds: &mut Rounds, front: &mut Front, effects: &[Effect]) {
        let Some(Guard { side, from, first, to, spine, .. }) = front.guard.take() else { return };
        front.some.pop();
        let last = std::mem::replace(&mut rounds.before, to);
        rounds.after = rounds.head;
        // Its blocks, and what is made in them.
        let (mut mine, mut open) = (vec![false; self.blocks.len()], vec![first]);
        while let Some(b) = open.pop() {
            if b != to && !std::mem::replace(&mut mine[b], true) {
                open.extend(successors(self.blocks[b].term).iter());
            }
        }
        let inside: Vec<usize> = (0..mine.len()).filter(|&b| mine[b]).collect();
        let mut here = vec![false; self.insts.len()];
        let mut stays = vec![false; self.insts.len()];
        let mut wanted = Vec::new();
        for &b in &inside {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                here[i as usize] = true;
                if self.lean_reads_memory(effects, i) || self.blocks[b].phis.contains(&i) {
                    wanted.push(i);
                }
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = self.blocks[b].term {
                wanted.push(c);
            }
        }
        while let Some(i) = wanted.pop() {
            if here[i as usize] && !std::mem::replace(&mut stays[i as usize], true) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(v) = v {
                        wanted.push(v);
                    }
                });
            }
        }
        for &i in inside.iter().flat_map(|&b| &self.blocks[b].body) {
            if let Op::Extract(V::Inst(of), _) = self.insts[i as usize].op {
                stays[i as usize] |= stays[of as usize];
            }
        }
        // (Without a read nothing is to be asked.)
        let asks = (0..here.len()).any(|i| stays[i] && self.lean_reads_memory(effects, i as u32));
        if !asks {
            self.blocks[from].term = Some(Term::Br(first));
        }
        let mut lines = Vec::new();
        for &b in &spine {
            let (stay, back): (Vec<u32>, Vec<u32>) = std::mem::take(&mut self.blocks[b].body).into_iter().partition(|&i| stays[i as usize]);
            self.blocks[b].body = stay;
            lines.extend(back);
        }
        for &i in &lines {
            here[i as usize] = false;
        }
        self.blocks[side].body.splice(0..0, lines);
        // What the rounds still ask for, by who asks.
        let mut asked: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for b in (0..mine.len()).filter(|&b| !mine[b]) {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(v) = v
                        && here[v as usize]
                    {
                        asked.entry(v).or_default().push(i);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = self.blocks[b].term
                && here[c as usize]
            {
                asked.entry(c).or_default();
            }
        }
        // (A view asks for what it is opened with, and so on.)
        let mut repl: HashMap<u32, V> = HashMap::new();
        let mut opened = Vec::new();
        let mut open: Vec<u32> = asked.keys().copied().collect();
        while let Some(i) = open.pop() {
            if repl.contains_key(&i) {
                continue;
            }
            let ty = self.insts[i as usize].ty;
            if self.lean_is_number(i) {
                let joined = if asks { self.lean_or_nothing(V::Inst(i), ty, last, from, to) } else { V::Inst(i) };
                repl.insert(i, joined);
            } else if matches!(self.lean_code(i), Some(57 | 216..=218)) {
                let op = self.insts[i as usize].op.clone();
                let mut needs = Vec::new();
                for_each_operand(&op, |v| {
                    if let V::Inst(v) = v
                        && here[v as usize]
                        && !repl.contains_key(&v)
                    {
                        needs.push(v);
                    }
                });
                if !needs.is_empty() {
                    open.push(i);
                    open.extend(needs);
                    continue;
                }
                let copy = self.push(side, ty, op);
                let V::Inst(line) = copy else { unreachable!("an instruction") };
                self.blocks[side].body.pop();
                opened.push(line);
                repl.insert(i, copy);
            } else {
                // (The parts of a read: each that is taken out there is taken out here, and joined.)
                for user in asked.get(&i).cloned().unwrap_or_default() {
                    let Op::Extract(of, n) = self.insts[user as usize].op else { unreachable!("only its parts are asked of what is no number and no view") };
                    let (ty, part) = (self.insts[user as usize].ty, self.extract(last, of, n));
                    let joined = if asks { self.lean_or_nothing(part, ty, last, from, to) } else { part };
                    repl.insert(user, joined);
                }
            }
        }
        self.blocks[side].body.splice(0..0, opened);
        let of = |v: V| match v {
            V::Inst(i) => repl.get(&i).copied().unwrap_or(v),
            v => v,
        };
        let joins: HashSet<u32> = self.blocks[to].phis.iter().copied().collect();
        for b in (0..mine.len()).filter(|&b| !mine[b]) {
            for i in self.blocks[b].phis.iter().chain(&self.blocks[b].body).copied().filter(|i| !joins.contains(i)).collect::<Vec<_>>() {
                map_operands(&mut self.insts[i as usize].op, |v| *v = of(*v));
            }
            if let Some(Term::CondBr(c, ..)) = &mut self.blocks[b].term {
                *c = of(*c);
            }
        }
        front.ahead.resize(self.insts.len(), true);
        for (ahead, here) in front.ahead.iter_mut().zip(&here) {
            *ahead &= !here;
        }
        for i in self.blocks[side].body.clone() {
            front.ahead[i as usize] = false;
        }
        front.moved.retain(|&i| here[i as usize] || front.ahead[i as usize]);
        front.reads += 1;
    }

    /// `v` of block `last`, or nothing for who comes to `to` from block `from`.
    fn lean_or_nothing(&mut self, v: V, ty: Ty, last: usize, from: usize, to: usize) -> V {
        let (joined, nothing) = (self.phi(to, ty), self.undef(ty));
        self.set_phi(joined, vec![(v, last), (nothing, from)]);
        joined
    }

    /// What `v` is in the first lane's first round, as far as its number alone tells, and that what the group counts is not nought.
    fn lean_first_lane_has(&self, v: V, rounds: &Rounds, front: &Front, depth: u32) -> Option<u64> {
        if v == rounds.thread || v == rounds.lane {
            return Some(0);
        }
        if let Some((_, k)) = self.lean_int_k(v) {
            return Some(k);
        }
        let depth = depth.checked_sub(1)?;
        let of = |v: V| self.lean_first_lane_has(v, rounds, front, depth);
        let bits = |v: V| self.lean_int_bits(self.type_of(v));
        match *self.lean_op_of(v)? {
            Op::Bin(op, a, b) => match (op, of(a), of(b)) {
                (_, Some(a), Some(b)) => int_bin(op, bits(v)?, a, b),
                (Bin::And | Bin::Mul, Some(0), _) | (Bin::And | Bin::Mul, _, Some(0)) if bits(v).is_some() => Some(0),
                _ => None,
            },
            Op::Cmp(p, a, b) if bits(a).is_some() => match (p, of(a), of(b)) {
                (_, Some(x), Some(y)) => Some(integer_compare(p, x, y, bits(a)?).into()),
                // (More than nought, where it is at least one.)
                (pred::IUGT | pred::NE, None, Some(0)) if self.lean_is_some(a, front) => Some(1),
                (pred::IULT | pred::NE, Some(0), None) if self.lean_is_some(b, front) => Some(1),
                (pred::IULE | pred::EQ, None, Some(0)) if self.lean_is_some(a, front) => Some(0),
                (pred::IUGE | pred::EQ, Some(0), None) if self.lean_is_some(b, front) => Some(0),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the whole number `v` is never nought.
    fn lean_is_some(&self, v: V, front: &Front) -> bool {
        front.some.contains(&v) || self.lean_int_bits(self.type_of(v)) == Some(32) && self.lean_unsigned_min(v, 4) > 0
    }

    /// What was sent ahead, only works something out, and would wait through all rounds while all it is made of waits as well, goes back to where they begin.
    fn lean_stay_in_rounds(&mut self, rounds: &Rounds, front: &Front) {
        // (By the rounds and by what stands in front of them.)
        let mut asked = vec![[0u32; 2]; self.insts.len()];
        for (b, block) in self.blocks.iter().enumerate() {
            let mut ask = |v: V| {
                if let V::Inst(i) = v {
                    asked[i as usize][usize::from(front.blocks[b])] += 1;
                }
            };
            block.phis.iter().chain(&block.body).for_each(|&i| for_each_operand(&self.insts[i as usize].op, &mut ask));
            if let Some(Term::CondBr(c, ..)) = block.term {
                ask(c);
            }
        }
        let is_view = |i: u32| matches!(self.lean_code(i), Some(57 | 216..=218));
        let mut back = HashSet::new();
        for &i in front.moved.iter().rev() {
            let op = &self.insts[i as usize].op;
            let works =
                matches!(op, Op::Bin(..) | Op::Cmp(..) | Op::Select(..) | Op::Cast(..)) && !matches!(op, Op::Bin(Bin::UDiv | Bin::URem | Bin::SDiv, ..));
            let [rounds, ahead] = asked[i as usize];
            if !works || rounds == 0 || ahead > 0 {
                continue;
            }
            let mut all_wait = true;
            for_each_operand(op, |v| all_wait &= !matches!(v, V::Inst(x) if asked[x as usize][0] == 0 && !is_view(x)));
            if all_wait {
                back.insert(i);
                for_each_operand(op, |v| {
                    if let V::Inst(x) = v {
                        asked[x as usize][0] += 1;
                        asked[x as usize][1] -= 1;
                    }
                });
            }
        }
        if back.is_empty() {
            return;
        }
        for (block, _) in self.blocks.iter_mut().zip(&front.blocks).filter(|b| *b.1) {
            block.body.retain(|i| !back.contains(i));
        }
        let lines = front.moved.iter().copied().filter(|i| back.contains(i));
        self.blocks[rounds.entry].body.splice(0..0, lines);
    }
}

#[cfg(test)]
mod tests;
