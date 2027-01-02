//! What the two sides of a branch do alike, done once.
//!
//! Where the lanes of a wave part, the card runs one side after the other, and what both do it does twice. No driver was seen to join the two: neither side
//! comes before the other.
//!
//! - [`Module::once_ahead`]: a read both sides make of one place, and what it takes to ask for it, stands in front of the branch. Every lane made it on the way
//!   it took, so no lane makes one it did not make before.
//! - [`Module::once_behind`]: what two sides end with alike stands behind them, where they meet, with a join for each operand that differs.
//!
//! Both are exact. Nothing goes that asks the lanes around it (a vote, a quad, a level a texture takes from its quad), nothing with an effect, and no read past
//! a write to what it may read. A read goes only where its view is one for all lanes there, or is said to differ between them: a place in the heap may be one
//! for the lanes of a side and not for those of both.
//!
//! The idea and its limits: NOTICE.md.

use super::super::idoms;
use super::lean::WaveUniform;
use super::*;

/// How far into a side is looked, in instructions: a value from further down would wait in a register all the way.
const FAR: usize = 256;
/// The most joins that are made for one read that goes behind its branch.
const JOINS: usize = 6;

/// What may become of an instruction that is done on both sides.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Goes {
    /// It computes: it may stand wherever its operands are.
    Freely,
    /// It opens a view at a place the program works out ([`Module::opens_one_view`]).
    Opens,
    /// It reads a buffer (`true`) or a texture, as long as nobody writes.
    WhileUnwritten(bool),
    Not,
}

/// What a write may change.
#[derive(Clone, Copy, Default)]
struct Written {
    buffers: bool,
    textures: bool,
}

impl Written {
    fn holds(self, goes: Goes) -> bool {
        match goes {
            Goes::Freely | Goes::Opens => true,
            Goes::WhileUnwritten(buffer) => !if buffer { self.buffers } else { self.textures },
            Goes::Not => false,
        }
    }

    fn and(self, other: Self) -> Self {
        Self { buffers: self.buffers || other.buffers, textures: self.textures || other.textures }
    }
}

/// An instruction by what it does and of what: two with the same one make the same.
pub(super) type Form = Vec<u64>;

/// Two instructions, one of each side, that become one.
struct Twins {
    /// Of each of the first side the one of the second, and back.
    of: FxHashMap<u32, u32>,
    back: FxHashMap<u32, u32>,
}

/// Per instruction: which ones read it, and whether a branch asks for it.
struct Users {
    of: Vec<Vec<u32>>,
    asked: Vec<bool>,
}

impl Module {
    fn is_whole(&self, i: u32) -> bool {
        matches!(self.types[self.insts[i as usize].ty.0 as usize], TypeDef::Int(_))
    }

    /// The name of the operation of DXIL that `i` is, and its number.
    fn operation(&self, i: u32) -> Option<(&str, i64, &[V])> {
        let Op::Call(f, args) = &self.insts[i as usize].op else { return None };
        let name = self.funcs[*f as usize].name.strip_prefix("dx.op.")?;
        Some((name, self.int_value(*args.first()?)?, args))
    }

    /// What may become of `i` ([`Goes`]).
    fn goes(&self, i: u32) -> Goes {
        match &self.insts[i as usize].op {
            // (A division by nought is not asked for where the program did not.)
            Op::Bin(Bin::UDiv | Bin::URem | Bin::SDiv, ..) if self.is_whole(i) => Goes::Not,
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => Goes::Freely,
            Op::Call(..) => {
                let Some((name, code, args)) = self.operation(i) else { return Goes::Not };
                let named = |n: usize| args.get(n).is_some_and(|&v| self.int_value(v).is_some());
                match code {
                    // Arithmetic (43 divides), halves and bits; what a stage is handed, the numbers of a thread; a row of constants, a view's properties.
                    6..=42 | 44..=56 | 130 | 131 | 4 | 93..=96 | 59 | 216 if !name.starts_with("deriv") => Goes::Freely,
                    // A view the code itself names.
                    217 if named(2) => Goes::Freely,
                    218 if named(1) => Goes::Freely,
                    217 | 218 => Goes::Opens,
                    // Reads that say their level: of textures, compared or gathered ones, and of buffers.
                    62 | 63 | 65 | 66 | 73 | 74 => Goes::WhileUnwritten(false),
                    68 | 139 => Goes::WhileUnwritten(true),
                    _ => Goes::Not,
                }
            }
            _ => Goes::Not,
        }
    }

    /// Whether `i` is a read that is worth a place of its own: not one of constants, which costs little.
    fn is_read(&self, i: u32) -> bool {
        matches!(self.goes(i), Goes::WhileUnwritten(_))
    }

    /// Whether the lanes that run `i` together read one view there, or are said not to. `alike`: whether a value is one for all of them.
    fn opens_one_view(&self, i: u32, alike: &mut dyn FnMut(V) -> bool) -> bool {
        let Some((_, code, args)) = self.operation(i) else { return true };
        let mut one = |mut view: V| {
            loop {
                let V::Inst(x) = view else { return false };
                let Some((_, code, args)) = self.operation(x) else { return false };
                let (place, differs) = match (code, args) {
                    (216, &[_, of, ..]) => {
                        view = of;
                        continue;
                    }
                    (217, &[_, _, place, differs, ..]) | (218, &[_, place, _, differs, ..]) => (place, differs),
                    _ => return false,
                };
                return self.int_value(differs).is_some_and(|n| n != 0) || alike(place);
            }
        };
        match (code, args) {
            (62 | 63 | 65 | 73 | 74, &[_, view, sampler, ..]) => one(view) && one(sampler),
            (59 | 66 | 68 | 139, &[_, view, ..]) => one(view),
            _ => true,
        }
    }

    /// Whether `v` is one value for all lanes that run block `b` together, where `v` stands on a side of `b`'s branch (`here`) and is to go in front of it: the
    /// lanes of the side may be fewer.
    fn alike_ahead(&self, v: V, b: usize, here: &FxHashMap<u32, usize>, alike: &WaveUniform, depth: u32) -> bool {
        match v {
            V::Inst(i) if here.contains_key(&i) => {
                let mut all = alike.uni[i as usize] && depth > 0;
                for_each_operand(&self.insts[i as usize].op, |v| all = all && self.alike_ahead(v, b, here, alike, depth - 1));
                all
            }
            v => alike.at(v, b),
        }
    }

    /// What `i` may change ([`Written`]).
    fn writes(&self, effects: &[Effect], i: u32) -> Written {
        let all = Written { buffers: true, textures: true };
        match &self.insts[i as usize].op {
            Op::Call(f, _) if effects[*f as usize] == Effect::Writes => match write_kind(&self.funcs[*f as usize]) {
                WriteKind::OutputOnly => Written::default(),
                _ if self.funcs[*f as usize].name == "dx.op.discard" => Written::default(),
                _ => all,
            },
            // (The group's memory is none a view shows.)
            _ => Written::default(),
        }
    }

    /// The instruction `i` with other operands, as numbers. `None` for a join and for what goes nowhere.
    pub(super) fn form(&self, i: u32, of: impl Fn(V) -> V) -> Option<Form> {
        let number = |v: V| match of(v) {
            V::Global(n) => u64::from(n),
            V::Func(n) => 1 << 32 | u64::from(n),
            V::Const(n) => 2 << 32 | u64::from(n),
            V::Inst(n) => 3 << 32 | u64::from(n),
        };
        let inst = &self.insts[i as usize];
        let mut form: Form = match &inst.op {
            Op::Bin(op, ..) => vec![0, *op as u64],
            Op::Cast(op, _) => vec![1, *op as u64],
            Op::Cmp(how, ..) => vec![2, u64::from(*how)],
            Op::Select(..) => vec![3, 0],
            Op::Extract(_, n) => vec![4, u64::from(*n)],
            Op::Call(f, _) => vec![5, u64::from(*f)],
            _ => return None,
        };
        form.push(u64::from(inst.ty.0));
        let first = form.len();
        for_each_operand(&inst.op, |v| form.push(number(v)));
        if let Op::Bin(Bin::Add | Bin::Mul | Bin::And | Bin::Or | Bin::Xor, ..) = inst.op
            && self.is_whole(i)
        {
            form[first..].sort_unstable();
        }
        Some(form)
    }

    /// What every lane that comes into block `start` runs of it and of the blocks behind it, as long as those are `start`'s own (`meet`: where its branch
    /// ends), and may stand in front of them: in order, each with its block.
    fn open_lines(&self, start: usize, meet: usize, tree: &Tree, behind: &[usize], effects: &[Effect]) -> Vec<(u32, usize)> {
        let mut out = Vec::new();
        let (mut written, mut seen) = (Written::default(), 0);
        let mut b = start;
        loop {
            for &i in &self.blocks[b].body {
                seen += 1;
                if seen > FAR {
                    return out;
                }
                if written.holds(self.goes(i)) {
                    out.push((i, b));
                }
                written = written.and(self.writes(effects, i));
            }
            let next = behind[b];
            // (The head of a loop is run again after what the loop writes.)
            let ends = next >= self.blocks.len() || next == meet || !dominates(&tree.idom, start, next);
            if ends || tree.preds[next].iter().any(|&p| dominates(&tree.idom, next, p)) {
                return out;
            }
            // What the ways from here to there do.
            let (mut open, mut been) = (successors(self.blocks[b].term).to_vec(), vec![b, next]);
            while let Some(x) = open.pop() {
                if !been.contains(&x) {
                    been.push(x);
                    seen += self.blocks[x].body.len();
                    written = self.blocks[x].body.iter().fold(written, |w, &i| w.and(self.writes(effects, i)));
                    open.extend(successors(self.blocks[x].term).iter());
                }
            }
            b = next;
        }
    }

    /// [`Self::once_ahead`] and [`Self::once_behind`], as far as their switches let them (`emit::sides_shared`): whether one found anything.
    pub(super) fn once_on_both_sides(&mut self) -> bool {
        let (ahead, behind) = crate::emit::sides_shared();
        let found = ahead && self.once_ahead() > 0;
        behind && self.once_behind() > 0 || found
    }

    /// Reads both sides of a branch make, with what they are made of, go in front of it. How many reads did.
    ///
    /// A branch all lanes of a wave take alike is left as it is: one side runs there, and nothing twice.
    pub(crate) fn once_ahead(&mut self) -> usize {
        if self.blocks.len() < 3 {
            return 0;
        }
        let tree = self.dominator_tree();
        let (mut behind, mut alike) = (None, None);
        let effects = self.effects();
        // Per block: whether it, or one it dominates, reads anything.
        let mut reads = vec![false; self.blocks.len()];
        for &b in tree.order.iter().rev() {
            reads[b] |= self.blocks[b].body.iter().any(|&i| self.is_read(i));
            reads[tree.idom[b]] |= reads[b];
        }
        let mut moved = 0;
        // (The branches inside first: what comes out of one may come out of the one around it.)
        for &b in tree.order.iter().rev() {
            let Some(Term::CondBr(c, yes, no)) = self.blocks[b].term else { continue };
            if yes == no || tree.preds[yes][..] != [b] || tree.preds[no][..] != [b] || !reads[yes] || !reads[no] {
                continue;
            }
            let behind = behind.get_or_insert_with(|| self.ways_meet(&tree));
            let meet = behind[b];
            let first = self.open_lines(yes, meet, &tree, behind, &effects);
            let second = self.open_lines(no, meet, &tree, behind, &effects);
            let mut made: FxHashMap<Form, u32> = FxHashMap::default();
            for &(i, _) in &first {
                if let Some(form) = self.form(i, |v| v) {
                    made.entry(form).or_insert(i);
                }
            }
            // Of each of the second side the one of the first that makes the same.
            let mut same: FxHashMap<u32, u32> = FxHashMap::default();
            let mut wanted: Vec<u32> = Vec::new();
            for &(i, _) in &second {
                let of = |v: V| match v {
                    V::Inst(x) => V::Inst(same.get(&x).copied().unwrap_or(x)),
                    v => v,
                };
                if let Some(&one) = self.form(i, of).and_then(|form| made.get(&form)) {
                    same.insert(i, one);
                    if self.is_read(i) {
                        wanted.push(one);
                    }
                }
            }
            if wanted.is_empty() {
                continue;
            }
            let one_for_all: &WaveUniform = alike.get_or_insert_with(|| self.lean_wave_uniformity());
            if one_for_all.at(c, b) {
                continue;
            }
            // With what each is made of, as far as the side makes it: that has a twin too, or the two would not be alike.
            let here: FxHashMap<u32, usize> = first.iter().copied().collect();
            let mut goes: FxHashMap<u32, ()> = FxHashMap::default();
            for read in wanted {
                let (mut open, mut with) = (vec![read], Vec::new());
                while let Some(i) = open.pop() {
                    if here.contains_key(&i) && !goes.contains_key(&i) && !with.contains(&i) {
                        with.push(i);
                        for_each_operand(&self.insts[i as usize].op, |v| {
                            if let V::Inst(x) = v {
                                open.push(x);
                            }
                        });
                    }
                }
                let mut alike = |v: V| self.alike_ahead(v, b, &here, one_for_all, 16);
                if with.iter().all(|&i| self.opens_one_view(i, &mut alike)) {
                    moved += with.iter().filter(|&&i| self.is_read(i)).count();
                    goes.extend(with.into_iter().map(|i| (i, ())));
                }
            }
            if goes.is_empty() {
                continue;
            }
            let mut stands = vec![None; self.insts.len()];
            for (&i, &one) in &same {
                if goes.contains_key(&one) {
                    stands[i as usize] = Some(V::Inst(one));
                }
            }
            for side in [&first, &second] {
                for &(_, home) in side.iter() {
                    self.blocks[home].body.retain(|i| !goes.contains_key(i) && stands[*i as usize].is_none());
                }
            }
            let lines = first.iter().map(|l| l.0).filter(|i| goes.contains_key(i));
            self.blocks[b].body.extend(lines);
            self.rewrite_values(&stands);
            // (What is uniform went by the instructions as they stood.)
            alike = None;
        }
        moved
    }

    /// Per block: the nearest one that every way from it goes through (`quad_gradients.rs` has the same); the number behind the last block's where there is none.
    pub(super) fn ways_meet(&self, tree: &Tree) -> Vec<usize> {
        let exit = self.blocks.len();
        let mut reverse = tree.preds.clone();
        reverse.push(Vec::new());
        for &b in &tree.order {
            if successors(self.blocks[b].term).is_empty() {
                reverse[exit].push(b);
            }
        }
        let behind = idoms(&reverse, exit);
        // (Blocks no end is reached from: a loop without one.)
        let endless: Vec<usize> = tree.order.iter().copied().filter(|&b| behind[b] == usize::MAX).collect();
        if endless.is_empty() {
            return behind;
        }
        reverse[exit].extend(endless);
        idoms(&reverse, exit)
    }

    /// Whether operand `n` of `i` may be a join: DXIL wants some to be constants, and a view is none.
    pub(super) fn may_differ(&self, i: u32, n: usize) -> bool {
        match &self.insts[i as usize].op {
            Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Select(..) => true,
            Op::Call(..) => self.operation(i).is_some_and(|(_, code, _)| match code {
                6..=42 | 44..=56 | 130 | 131 => n > 0,
                // (Before the offsets of a texture's read stand its coordinates, behind them its level, its changes or what it is compared with.)
                62 | 65 | 74 => matches!(n, 3..=6 | 10),
                63 => matches!(n, 3..=6 | 10..=16),
                73 => matches!(n, 3..=6),
                66 => matches!(n, 2..=5),
                59 | 68 | 139 => n == 2,
                _ => false,
            }),
            _ => false,
        }
    }

    /// What two sides do alike before they meet goes behind that place, once. How many instructions of one side did.
    ///
    /// Worth it where there are fewer instructions then, the joins among them; a read may cost a few joins ([`JOINS`]).
    pub(crate) fn once_behind(&mut self) -> usize {
        let mut moved = 0;
        for _ in 0..8 {
            let found = self.behind_round();
            if found == 0 {
                break;
            }
            moved += found;
        }
        moved
    }

    fn behind_round(&mut self) -> usize {
        if self.blocks.len() < 4 {
            return 0;
        }
        let tree = self.dominator_tree();
        let effects = self.effects();
        // Who reads what, as the program stands when the round begins; a block a round has changed waits for the next.
        let mut users = Users { of: vec![Vec::new(); self.insts.len()], asked: vec![false; self.insts.len()] };
        for &b in &tree.order {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(x) = v {
                        users.of[x as usize].push(i);
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = self.blocks[b].term {
                users.asked[c as usize] = true;
            }
        }
        let mut stands: Vec<Option<V>> = vec![None; self.insts.len()];
        let mut touched = vec![false; self.blocks.len()];
        let (mut moved, mut alike) = (0, None);
        for &meet in &tree.order {
            let &[p, q] = &tree.preds[meet][..] else { continue };
            let only = |b: usize| matches!(self.blocks[b].term, Some(Term::Br(_)));
            if p == q || !only(p) || !only(q) || [p, q, meet].iter().any(|&b| touched[b]) || [p, q].iter().any(|&b| dominates(&tree.idom, meet, b)) {
                continue;
            }
            let Some((twins, new)) = self.alike_at_the_end(meet, [p, q], &users, &effects, &mut alike) else { continue };
            // (What is one for all lanes, too, goes by the program as it stood.)
            alike.get_or_insert_with(|| self.lean_wave_uniformity());
            moved += twins.of.len();
            touched[p] = true;
            touched[q] = true;
            touched[meet] = true;
            self.put_behind(meet, [p, q], &twins, &new, &mut stands);
        }
        if moved > 0 {
            stands.resize(self.insts.len(), None);
            self.rewrite_values(&stands);
        }
        moved
    }

    /// What the two values are on the two ways into a block where a join of it has them.
    fn arms_of(&self, join: u32, [p, q]: [usize; 2]) -> Option<(V, V)> {
        let Op::Phi(ways) = &self.insts[join as usize].op else { return None };
        let on = |b: usize| ways.iter().find(|w| w.1 == b).map(|w| w.0);
        Some((on(p)?, on(q)?))
    }

    /// The operands of an instruction, in order.
    pub(super) fn operands(&self, i: u32) -> Vec<V> {
        let mut all = Vec::new();
        for_each_operand(&self.insts[i as usize].op, |v| all.push(v));
        all
    }

    /// What blocks `p` and `q`, which meet in `meet`, do alike and hand on there alone, with the pairs of operands that differ. `None` where it is not worth it.
    /// `users` and `alike` go by the program as it stood when the round began: a block that has changed since is not asked about.
    fn alike_at_the_end(&self, meet: usize, [p, q]: [usize; 2], users: &Users, effects: &[Effect], alike: &mut Option<WaveUniform>) -> Option<(Twins, Vec<(V, V)>)> {
        let joins: Vec<(u32, V, V)> = self.blocks[meet].phis.iter().filter_map(|&j| self.arms_of(j, [p, q]).map(|(x, y)| (j, x, y))).collect();
        // (A join with a way more or less is not to be understood.)
        if joins.is_empty() || joins.len() != self.blocks[meet].phis.len() {
            return None;
        }
        // What may go down out of a side: nobody may write behind a read.
        let free = |b: usize| {
            let mut written = Written::default();
            let mut free: FxHashMap<u32, usize> = FxHashMap::default();
            for (n, &i) in self.blocks[b].body.iter().enumerate().rev().take(FAR) {
                if written.holds(self.goes(i)) && self.goes(i) != Goes::Opens && !users.asked[i as usize] {
                    free.insert(i, n);
                }
                written = written.and(self.writes(effects, i));
            }
            free
        };
        let (first, second) = (free(p), free(q));
        if first.is_empty() || second.is_empty() {
            return None;
        }
        let kind = |i: u32| self.form(i, |_| V::Global(0));
        let mut twins = Twins { of: FxHashMap::default(), back: FxHashMap::default() };
        let mut open: Vec<(V, V)> = joins.iter().map(|j| (j.1, j.2)).collect();
        while let Some(pair) = open.pop() {
            let (V::Inst(x), V::Inst(y)) = pair else { continue };
            if !first.contains_key(&x) || !second.contains_key(&y) || twins.of.contains_key(&x) || twins.back.contains_key(&y) {
                continue;
            }
            if kind(x).is_none() || kind(x) != kind(y) {
                continue;
            }
            // (Both read one view, or neither goes: the first's tells. Of a view opened on the side itself the code names the place.)
            let asks = matches!(self.operation(x), Some((_, 59 | 62 | 63 | 65 | 66 | 68 | 73 | 74 | 139, _)));
            if asks && !self.opens_one_view(x, &mut |v| matches!(v, V::Const(_)) || alike.get_or_insert_with(|| self.lean_wave_uniformity()).at(v, meet)) {
                continue;
            }
            twins.of.insert(x, y);
            twins.back.insert(y, x);
            open.extend(self.operands(x).into_iter().zip(self.operands(y)));
        }
        if twins.of.is_empty() {
            return None;
        }
        // What is asked for elsewhere stays, and with it what it is made of, as far as that cannot be a join.
        let in_meet: FxHashMap<u32, (V, V)> = joins.iter().map(|&(j, x, y)| (j, (x, y))).collect();
        loop {
            let pair = |x: V, y: V| matches!((x, y), (V::Inst(x), V::Inst(y)) if twins.of.get(&x) == Some(&y));
            let goes = |x: u32, y: u32| {
                // Each reader of the one is a twin of a reader of the other, and reads it in the same places; or a join of both.
                let read = |mine: &[u32], own: V, other: V, first: bool| {
                    mine.iter().all(|u| match in_meet.get(u) {
                        Some(&(a, b)) => if first { a == own && b == other } else { b == own && a == other },
                        None => {
                            let twin = if first { twins.of.get(u) } else { twins.back.get(u) };
                            twin.is_some_and(|&t| self.operands(*u).into_iter().zip(self.operands(t)).all(|(a, b)| (a == own) == (b == other)))
                        }
                    })
                };
                read(&users.of[x as usize], V::Inst(x), V::Inst(y), true)
                    && read(&users.of[y as usize], V::Inst(y), V::Inst(x), false)
                    && self.operands(x).into_iter().zip(self.operands(y)).enumerate().all(|(n, (a, b))| {
                        let scalar = || matches!(self.types[self.type_of(a).0 as usize], TypeDef::Int(_) | TypeDef::Float | TypeDef::Double);
                        a == b || pair(a, b) || self.may_differ(x, n) && scalar() && self.type_of(a) == self.type_of(b)
                    })
            };
            let stays: Vec<(u32, u32)> = twins.of.iter().map(|(&x, &y)| (x, y)).filter(|&(x, y)| !goes(x, y)).collect();
            if stays.is_empty() {
                break;
            }
            for (x, y) in stays {
                twins.of.remove(&x);
                twins.back.remove(&y);
            }
        }
        if twins.of.is_empty() {
            return None;
        }
        // The joins that are needed, less those that are there, and those that go.
        let mut new: Vec<(V, V)> = Vec::new();
        let (mut reads, mut lines) = (0, 0);
        let mut order: Vec<u32> = twins.of.keys().copied().collect();
        order.sort_unstable_by_key(|x| first[x]);
        for &x in &order {
            reads += usize::from(self.is_read(x));
            lines += 1;
            for (a, b) in self.operands(x).into_iter().zip(self.operands(twins.of[&x])) {
                let twin = matches!((a, b), (V::Inst(a), V::Inst(b)) if twins.of.get(&a) == Some(&b));
                if a != b && !twin && !new.contains(&(a, b)) && !joins.iter().any(|j| (j.1, j.2) == (a, b)) {
                    new.push((a, b));
                }
            }
        }
        let gone = joins.iter().filter(|j| matches!((j.1, j.2), (V::Inst(a), V::Inst(b)) if twins.of.get(&a) == Some(&b))).count();
        // (Without a read: one more join than before at the most. A register a join keeps is not free, and a line that computes is cheap.)
        let worth = if reads > 0 { new.len() <= JOINS * reads && new.len() <= lines + gone + 2 * reads } else { new.len() < lines + gone && new.len() <= gone + 1 };
        worth.then_some((twins, new))
    }

    /// Takes the twins out of their sides and puts one of each behind them.
    fn put_behind(&mut self, meet: usize, [p, q]: [usize; 2], twins: &Twins, new: &[(V, V)], stands: &mut Vec<Option<V>>) {
        let mut joined: Vec<(V, V, V)> = self.blocks[meet].phis.iter().filter_map(|&j| self.arms_of(j, [p, q]).map(|(x, y)| (x, y, V::Inst(j)))).collect();
        for &(a, b) in new {
            let ty = self.type_of(a);
            let join = self.phi(meet, ty);
            self.set_phi(join, vec![(a, p), (b, q)]);
            joined.push((a, b, join));
        }
        let lines: Vec<u32> = self.blocks[p].body.iter().copied().filter(|i| twins.of.contains_key(i)).collect();
        for &x in &lines {
            let others = self.operands(twins.of[&x]);
            let mut n = 0;
            let mut op = self.insts[x as usize].op.clone();
            map_operands(&mut op, |a| {
                let b = others[n];
                n += 1;
                let twin = matches!((a, b), (V::Inst(a), V::Inst(b)) if twins.of.get(&a) == Some(&b));
                if a == b || twin { a } else { joined.iter().find(|j| (j.0, j.1) == (a, b)).expect("a join of both").2 }
            });
            self.insts[x as usize].op = op;
        }
        stands.resize(self.insts.len(), None);
        for &(a, b, join) in &joined {
            if let (V::Inst(a), V::Inst(b), V::Inst(join)) = (a, b, join)
                && twins.of.get(&a) == Some(&b)
            {
                stands[join as usize] = Some(V::Inst(a));
            }
        }
        self.blocks[p].body.retain(|i| !twins.of.contains_key(i));
        self.blocks[q].body.retain(|i| !twins.back.contains_key(i));
        let rest = std::mem::replace(&mut self.blocks[meet].body, lines);
        self.blocks[meet].body.extend(rest);
    }
}

#[cfg(test)]
mod tests;
