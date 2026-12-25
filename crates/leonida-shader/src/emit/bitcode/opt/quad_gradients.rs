//! `LEONIDA_LAYER_GRADIENTS`: a texture read behind a branch only some pixels of a quad take reads
//! the level the whole quad asks for.
//!
//! A read that names no level takes it from the changes of its coordinates across the four pixels
//! of a quad. The console's texture unit has them from the four lanes' registers whatever EXEC
//! says: coordinates made above the branch are there in the lanes that did not take it, and the
//! level is right. An NVIDIA card has the changes of a quad only where its four pixels are at the
//! read; where one is not they are zero and it reads the finest level, whatever the distance and
//! wherever the coordinates were made (RTX 4070): textures that alias along every edge of a
//! branch, others at each picture.
//!
//! Each such read, in a block that a branch on a pixel's own value leaves to some pixels of a quad,
//! is a read by gradients (`sampleGrad`). Where the card has changes of its own, which is where the
//! quad is whole, they are those: nothing moves there. Where it has none they are made. The changes
//! of the values above are taken at the end of the nearest block above that the quad runs whole,
//! and what the program makes of the values up to the coordinate is made of their changes: a sum of
//! a sum, a product by a factor, the way a choice or a join takes, each as this pixel has it. What
//! memory gives a pixel is taken for something that does not change. A bias multiplies the changes
//! by its power of two; the sampler's own still counts.
//!
//! Not the console's where it makes a coordinate in the branch: a lane that did not take it holds
//! something else in the register there, and the level is a coarse one by accident. Here it is the
//! level this pixel's own coordinate asks for.
//!
//! Left as they are: a read none of whose coordinates comes from such a change, one at a coordinate
//! that a loop of one block makes around it, one through a view whose shape is not known, a
//! comparison, a question which level a read would take.
// Adapted: see docs/credits.md.

use super::pressure::post_dominators;
use super::*;

/// `dx.op.sample`, `dx.op.sampleBias`, `dx.op.sampleGrad`.
const SAMPLE: u64 = 60;
const SAMPLE_BIAS: u64 = 61;
const SAMPLE_GRAD: u32 = 63;
/// `dx.op.quadReadLaneAt`.
const QUAD_READ: u32 = 122;
/// `dx.op.unary` of `FAbs`, `Saturate`, `Exp` (base 2), `Frc`, `DerivCoarseX`, `DerivCoarseY`.
const FABS: u64 = 6;
const SATURATE: u64 = 7;
const EXP2: u32 = 21;
const FRC: u64 = 22;
const COARSE: [u32; 2] = [83, 84];
/// `dx.op.binary` of `FMax`, `FMin`.
const FMAX: u64 = 35;
const FMIN: u64 = 36;
/// `dx.op.tertiary` of `FMad`.
const FMAD: u64 = 46;
/// Of a read's arguments, by place: its view, its first coordinate, and the bias behind its offsets.
const VIEW: usize = 1;
const COORDINATES: usize = 3;
const BIAS: usize = 10;
/// The most instructions made for the changes of one read.
const MOST_MADE: usize = 128;

/// One read without a level in a split block.
struct Read {
    block: usize,
    id: u32,
    /// [`SAMPLE`] or [`SAMPLE_BIAS`].
    code: u64,
}

/// What a program's reads share while they are rewritten.
struct Above {
    tree: Tree,
    /// Per instruction: the block it is in, and whether its value can differ in a quad.
    home: Vec<usize>,
    pixels: Vec<bool>,
    /// Changes across and down the quad: taken at the end of a block above, by that block; made of
    /// those in a block below, by both; joined where a value joins, by the first.
    taken: HashMap<(usize, V), [V; 2]>,
    steps: HashMap<(usize, usize, V), Change>,
    joined: HashMap<(usize, V), Change>,
    /// The read being rewritten: its block, and the instructions there were before.
    read: usize,
    from: usize,
    /// Whether steps go to the end of a block for a value that joins behind it, not before a read.
    ends: bool,
}

/// What a coordinate changes by across and down the quad.
#[derive(Clone, Copy)]
struct Change {
    by: [V; 2],
    /// Whether it comes from a change taken above at all.
    known: bool,
}

/// The gradient components of a view of DXIL resource kind `kind`: 1D and 1D arrays take
/// one, 2D and 2D arrays two, 3D, cubes and cube arrays three; other kinds take no sample.
fn gradient_width(kind: u64) -> Option<usize> {
    match kind {
        1 | 6 => Some(1),
        2 | 7 => Some(2),
        4 | 5 | 9 => Some(3),
        _ => None,
    }
}

/// Calls whose value is a pixel's own (its inputs, its place in the quad or the sample, its
/// helper flag, a neighbour's value): where a per-pixel difference starts.
fn per_pixel_source(name: &str) -> bool {
    const SOURCES: [&str; 14] = [
        "dx.op.loadInput.",
        "dx.op.attributeAtVertex.",
        "dx.op.evalSnapped.",
        "dx.op.evalSampleIndex.",
        "dx.op.evalCentroid.",
        "dx.op.sampleIndex.",
        "dx.op.coverage.",
        "dx.op.innerCoverage.",
        "dx.op.barycentrics",
        "dx.op.isHelperLane.",
        "dx.op.quadOp.",
        "dx.op.waveGetLaneIndex.",
        "dx.op.atomic",
        "dx.op.renderTargetGetSamplePosition.",
    ];
    SOURCES.iter().any(|s| name.starts_with(s))
}

/// Calls whose value is the same in every lane that runs them, whatever their arguments.
fn wave_wide(name: &str) -> bool {
    [
        "dx.op.waveReadLaneFirst.",
        "dx.op.waveActive",
        "dx.op.waveAnyTrue.",
        "dx.op.waveAllTrue.",
        "dx.op.waveAllEqual.",
    ]
    .iter()
    .any(|s| name.starts_with(s))
}

impl Module {
    /// Whether instruction `i` gives a value that can differ between the pixels of a quad, its
    /// operands' taints given (`taint`): from a [`per_pixel_source`] or from such an operand.
    /// Memory read at a place that is not a pixel's own (a material's constants, the title's
    /// tables) is not; a quad read at a fixed lane is the quad's (`quadReadLaneAt`), a wave-wide
    /// operation the wave's.
    fn per_pixel_value(&self, i: u32, taint: &[bool]) -> bool {
        let of = |v: V| matches!(v, V::Inst(j) if taint[j as usize]);
        if self.quad_reduction(V::Inst(i)) {
            return false;
        }
        match &self.insts[i as usize].op {
            Op::Call(f, args) => {
                let name = self.funcs[*f as usize].name.as_str();
                if per_pixel_source(name) {
                    true
                } else if wave_wide(name) {
                    false
                } else if name.starts_with("dx.op.quadReadLaneAt.")
                    || name.starts_with("dx.op.waveReadLaneAt.")
                {
                    args.get(2).is_none_or(|&lane| of(lane))
                } else {
                    args.iter().any(|&a| of(a))
                }
            }
            Op::Load(p) => !self.is_const_global_ptr(*p) || of(*p),
            Op::AtomicRmw(..) | Op::CmpXchg(..) => true,
            op => {
                let mut any = false;
                for_each_operand(op, |v| any |= of(v));
                any
            }
        }
    }

    /// The call `v` is, when it is a quad read of one value: `(value, Some(lane))` for
    /// `quadReadLaneAt` at a fixed lane, `(value, None)` with the exchange (0 across x, 1 across
    /// y, 2 the diagonal) for `quadOp`, as `Err`.
    fn quad_read(&self, v: V) -> Option<(V, Result<u64, u64>)> {
        let V::Inst(i) = v else { return None };
        let Op::Call(f, args) = &self.insts[i as usize].op else {
            return None;
        };
        let name = self.funcs[*f as usize].name.as_str();
        let k = |n: usize| args.get(n).and_then(|&a| self.int_k(a)).map(|k| k.1);
        if name.starts_with("dx.op.quadReadLaneAt.") {
            Some((*args.get(1)?, Ok(k(2)?)))
        } else if name.starts_with("dx.op.quadOp.") {
            Some((*args.get(1)?, Err(k(2)?)))
        } else {
            None
        }
    }

    /// Whether `v` combines one value over the four pixels of its quad, the same in each: an
    /// `or`, `and`, `xor`, `add` or `mul` of the value read at the four lanes (`quadReadLaneAt`,
    /// with the value itself or not), of the value and its three exchanges (`quadOp`), or of
    /// such a combination across x and then across y.
    fn quad_reduction(&self, v: V) -> bool {
        let V::Inst(i) = v else { return false };
        let Op::Bin(op, a, b, _) = self.insts[i as usize].op else {
            return false;
        };
        if !matches!(op, Bin::Or | Bin::And | Bin::Xor | Bin::Add | Bin::Mul) {
            return false;
        }
        if self.quad_pairs(op, a, b) {
            return true;
        }
        // The leaves of the tree of `op` rooted at `v` (at most eight).
        let mut leaves = Vec::new();
        let mut stack = vec![v];
        while let Some(x) = stack.pop() {
            match x {
                V::Inst(j) => match self.insts[j as usize].op {
                    Op::Bin(o, a, b, _) if o == op && leaves.len() + stack.len() < 8 => {
                        stack.extend([a, b])
                    }
                    _ => leaves.push(x),
                },
                _ => return false,
            }
        }
        // The value every leaf reads (or is), and the lanes and exchanges seen.
        let mut base = None;
        let (mut lanes, mut exchanges, mut own) = (0u8, 0u8, false);
        for &leaf in &leaves {
            let (of, read) = match self.quad_read(leaf) {
                Some((of, read)) => (of, Some(read)),
                None => (leaf, None),
            };
            if *base.get_or_insert(of) != of {
                return false;
            }
            match read {
                Some(Ok(lane @ 0..=3)) => lanes |= 1 << lane,
                Some(Err(d @ 0..=2)) => exchanges |= 1 << d,
                None => own = true,
                _ => return false,
            }
        }
        lanes == 0xf || (own && exchanges == 0x7)
    }

    /// `op(y, quadOp(y, d))` with `y` = `op(x, quadOp(x, e))`, the exchanges across x and
    /// across y in either order: `x` combined over its quad.
    fn quad_pairs(&self, op: Bin, a: V, b: V) -> bool {
        // `l` the value, `r` its exchange: the exchange's axis, or none.
        let across = |l: V, r: V| match self.quad_read(r) {
            Some((x, Err(d))) if x == l && d < 2 => Some(d),
            _ => None,
        };
        let outer = across(a, b)
            .map(|d| (a, d))
            .or(across(b, a).map(|d| (b, d)));
        let Some((V::Inst(y), d)) = outer else {
            return false;
        };
        let Op::Bin(o, p, q, _) = self.insts[y as usize].op else {
            return false;
        };
        let inner = across(p, q).or(across(q, p));
        o == op && inner.is_some_and(|e| e != d)
    }

    /// Per block: whether a branch on a value that can differ between the pixels of a quad
    /// ([`Self::per_pixel_value`]) and between lanes (`UniformAnalysis`: not wave-uniform)
    /// leaves it to some of them only (the blocks between such a branch and the block that
    /// post-dominates it); and per instruction, whether its value can so differ. A phi where such a branch joins, and a value made between it and
    /// its join that is read past the join (a loop's count at a per-pixel exit), differ too.
    fn split_quad_blocks(&self, reached: &[bool], tree: &Tree) -> (Vec<bool>, Vec<bool>) {
        let (n, ni) = (self.blocks.len(), self.insts.len());
        let mut split = vec![false; n];
        let ua = self.uniform_analysis(Scope::plain());
        let ipdom = post_dominators(self, tree);
        let mut home = vec![usize::MAX; ni];
        let mut order = Vec::new();
        let mut users = vec![Vec::new(); ni];
        for &b in tree.order.iter().filter(|&&b| reached[b]) {
            for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                home[i as usize] = b;
                order.push(i);
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(j) = v {
                        users[j as usize].push(i);
                    }
                });
            }
        }
        let mut taint = vec![false; ni];
        let mut taken = vec![false; n];
        let mut inside = vec![usize::MAX; n];
        loop {
            let mut changed = true;
            while changed {
                changed = false;
                for &i in &order {
                    if !taint[i as usize] && self.per_pixel_value(i, &taint) {
                        taint[i as usize] = true;
                        changed = true;
                    }
                }
            }
            let mut grew = false;
            for &d in &tree.order {
                if !reached[d] || taken[d] {
                    continue;
                }
                let Some(Term::CondBr(c, t, f)) = self.blocks[d].term else {
                    continue;
                };
                let pixel = matches!(c, V::Inst(j) if taint[j as usize]);
                if t == f || !pixel || ua.at(c, d) != Level::Divergent {
                    continue;
                }
                taken[d] = true;
                grew = true;
                let stop = ipdom.get(d).copied().unwrap_or(usize::MAX);
                let mut region = Vec::new();
                let mut stack = vec![t, f];
                while let Some(b) = stack.pop() {
                    if b == stop || b >= n || inside[b] == d {
                        continue;
                    }
                    inside[b] = d;
                    split[b] = true;
                    region.push(b);
                    stack.extend(successors(self.blocks[b].term).iter().copied());
                }
                if stop < n {
                    for &p in &self.blocks[stop].phis {
                        if let Op::Phi(inc) = &self.insts[p as usize].op
                            && inc.iter().any(|x| x.0 != inc[0].0)
                        {
                            taint[p as usize] = true;
                        }
                    }
                }
                for &b in &region {
                    for &i in self.blocks[b].phis.iter().chain(&self.blocks[b].body) {
                        for &u in &users[i as usize] {
                            let at = home[u as usize];
                            if at < n && inside[at] != d {
                                let phi = matches!(self.insts[u as usize].op, Op::Phi(_));
                                taint[if phi { u } else { i } as usize] = true;
                            }
                        }
                    }
                }
                // (and a branch past the join on a value made before it)
                for e in (0..n).filter(|&e| reached[e] && inside[e] != d) {
                    if let Some(Term::CondBr(V::Inst(j), ..)) = self.blocks[e].term
                        && home[j as usize] < n
                        && inside[home[j as usize]] == d
                    {
                        taint[j as usize] = true;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        (split, taint)
    }

    /// The DXIL resource kind of view handle `view`, when it is an annotated handle.
    fn view_kind(&self, view: V) -> Option<u64> {
        let V::Inst(h) = view else { return None };
        let Op::Call(f, args) = &self.insts[h as usize].op else {
            return None;
        };
        if self.funcs[*f as usize].name != "dx.op.annotateHandle" {
            return None;
        }
        let V::Const(p) = *args.get(2)? else {
            return None;
        };
        let Const::Aggregate(fields) = &self.consts[p as usize].1 else {
            return None;
        };
        match self.consts[*fields.first()? as usize].1 {
            Const::Int(k) => Some(k as u64 & 0xff),
            _ => None,
        }
    }

    /// The reads without a level in the split blocks.
    fn split_reads(&self, reached: &[bool], split: &[bool]) -> Vec<Read> {
        let mut reads = Vec::new();
        for block in (0..self.blocks.len()).filter(|&b| reached[b] && split[b]) {
            for &id in &self.blocks[block].body {
                let Op::Call(f, args) = &self.insts[id as usize].op else {
                    continue;
                };
                let code = args.first().and_then(|&a| self.int_k(a)).map(|k| k.1);
                let name = self.funcs[*f as usize].name.as_str();
                let (code, starts, len) = match code {
                    Some(code @ SAMPLE) => (code, "dx.op.sample.", 11),
                    Some(code @ SAMPLE_BIAS) => (code, "dx.op.sampleBias.", 12),
                    _ => continue,
                };
                if name.starts_with(starts) && args.len() == len {
                    reads.push(Read { block, id, code });
                }
            }
        }
        reads
    }

    /// Whether `v`'s value can differ between the pixels of a quad.
    fn differs(a: &Above, v: V) -> bool {
        matches!(v, V::Inst(i) if a.pixels[i as usize])
    }

    /// Whether `v` is there at the end of block `at`.
    fn there(a: &Above, at: usize, v: V) -> bool {
        match v {
            V::Inst(i) => a
                .home
                .get(i as usize)
                .is_some_and(|&home| home != usize::MAX && a.tree.dominates(home, at)),
            _ => true,
        }
    }

    fn is_float(&self, v: V) -> bool {
        let ty = &self.types[self.type_of(v).0 as usize];
        matches!(ty, TypeDef::Float | TypeDef::Half)
    }

    /// Whether `v` is one a change can be of: a float, a 16-bit float or the bits of a float.
    fn has_change(&self, v: V) -> bool {
        self.is_float(v) || matches!(self.types[self.type_of(v).0 as usize], TypeDef::Int(32))
    }

    /// The changes of `x` across and down the quad, at the end of block `at`, which the quad runs
    /// whole: its second and its third pixel's less its first's, as a read that names no level has
    /// them. Read pixel by pixel: a derivative there (`DerivCoarse`) is the same number, but the
    /// card's compiler is free to work it out where it is used, behind the branch, where it is zero
    /// again (RTX 4070).
    fn taken_at(&mut self, a: &mut Above, at: usize, x: V) -> [V; 2] {
        if let Some(&taken) = a.taken.get(&(at, x)) {
            return taken;
        }
        let (float, value) = (self.float(), self.as_float(at, x));
        let [first, across, down] = [0, 1, 2].map(|lane| {
            let lane = self.i32(lane);
            self.emit_dx_op(
                at,
                "quadReadLaneAt.f32",
                Attr::NoUnwind,
                float,
                QUAD_READ,
                &[value, lane],
            )
        });
        let taken = [across, down].map(|x| self.bin(at, Bin::Sub, x, first));
        a.taken.insert((at, x), taken);
        taken
    }

    /// `v`, a float, a 16-bit float or the bits of a float, as a float.
    fn as_float(&mut self, block: usize, v: V) -> V {
        let (ty, float) = (self.type_of(v), self.float());
        match self.types[ty.0 as usize] {
            TypeDef::Half => self.cast(block, Cast::FpExt, v, float),
            TypeDef::Int(32) => self.cast(block, Cast::Bitcast, v, float),
            _ => v,
        }
    }

    /// The change of `v` (a float, a 16-bit float or a float's bits) at the end of block `here`,
    /// where `v` is there, from changes taken at the end of block `at`. None once the read has cost
    /// [`MOST_MADE`] instructions.
    fn change_of(&mut self, a: &mut Above, at: usize, here: usize, v: V) -> Option<Change> {
        let none = Change {
            by: [self.f32(0); 2],
            known: false,
        };
        let V::Inst(i) = v else { return Some(none) };
        if !Self::differs(a, v) {
            return Some(none);
        }
        // (steps at a block's end are none of a read's in it)
        let place = here + if a.ends { self.blocks.len() } else { 0 };
        let made = a
            .steps
            .get(&(place, at, v))
            .or_else(|| a.joined.get(&(at, v)));
        if let Some(&made) = made {
            return Some(made);
        }
        if self.insts.len() > a.from + MOST_MADE {
            return None;
        }
        let made = if Self::there(a, at, v) && !self.follows(a, i) {
            Change {
                by: self.taken_at(a, at, v),
                known: true,
            }
        } else {
            self.change_by_steps(a, at, here, i, none)?
        };
        a.steps.insert((place, at, v), made);
        Some(made)
    }

    /// Whether the change of the value `i` is asked of what it is made of where its own is there to
    /// take: a step by terms and factors alike in the quad, from a change other coordinates may
    /// come from too, so that less is kept from above.
    fn follows(&self, a: &Above, i: u32) -> bool {
        let differ = |of: &[V]| of.iter().filter(|&&v| Self::differs(a, v)).count();
        match &self.insts[i as usize].op {
            Op::Cast(Cast::Bitcast | Cast::FpExt | Cast::FpTrunc, x) => self.has_change(*x),
            &Op::Bin(Bin::Add | Bin::Sub | Bin::Mul, x, y, _) => {
                self.is_float(x) && differ(&[x, y]) == 1
            }
            &Op::Bin(Bin::SDiv, x, y, _) => self.is_float(x) && differ(&[y]) == 0,
            Op::Call(f, args) => self.is_fmad(*f, args) && differ(&args[1..4]) == 1,
            _ => false,
        }
    }

    /// [`Self::change_of`] of the value `i` from the changes of what it is made of, `none` where
    /// they do not say it.
    fn change_by_steps(
        &mut self,
        a: &mut Above,
        at: usize,
        here: usize,
        i: u32,
        none: Change,
    ) -> Option<Change> {
        let v = V::Inst(i);
        let made = match self.insts[i as usize].op.clone() {
            Op::Cast(Cast::Bitcast | Cast::FpExt | Cast::FpTrunc, x) if self.has_change(x) => {
                self.change_of(a, at, here, x)?
            }
            Op::Bin(op @ (Bin::Add | Bin::Sub), x, y, _) if self.is_float(x) => {
                let (x, y) = (
                    self.change_of(a, at, here, x)?,
                    self.change_of(a, at, here, y)?,
                );
                self.steps_of(x, y, |m, x, y| m.step(here, op, x, y))
            }
            Op::Bin(Bin::Mul, x, y, _) if self.is_float(x) => self.product(a, at, here, x, y)?,
            Op::Bin(Bin::SDiv, x, y, _) if self.is_float(x) => {
                // (x' - v y') / y
                let (x, by) = (
                    self.change_of(a, at, here, x)?,
                    self.change_of(a, at, here, y)?,
                );
                let [v, y] = [v, y].map(|v| self.as_float(here, v));
                self.steps_of(x, by, |m, x, by| {
                    let by = m.step(here, Bin::Mul, by, v);
                    let less = m.step(here, Bin::Sub, x, by);
                    m.step(here, Bin::SDiv, less, y)
                })
            }
            Op::Select(c, x, y) => self.picked(a, at, here, c, x, y)?,
            Op::Phi(incoming) => {
                // (a loop's value comes from itself: its change is there before it is known)
                let (block, float) = (a.home[i as usize], self.float());
                let by = [0, 1].map(|_| self.phi(block, float));
                a.joined.insert((at, v), Change { by, known: false });
                let mut ways = [Vec::new(), Vec::new()];
                let mut known = false;
                let within = std::mem::replace(&mut a.ends, true);
                for (x, from) in incoming {
                    // (a loop of one block: what is made at its end would come before the read)
                    if from == a.read {
                        return None;
                    }
                    let x = self.change_of(a, at, from, x)?;
                    known |= x.known;
                    for (way, ways) in ways.iter_mut().enumerate() {
                        ways.push((x.by[way], from));
                    }
                }
                a.ends = within;
                for (by, ways) in by.into_iter().zip(ways) {
                    self.set_phi(by, ways);
                }
                let made = Change { by, known };
                a.joined.insert((at, v), made);
                made
            }
            Op::Call(f, args) if self.is_fmad(f, &args) => {
                let product = self.product(a, at, here, args[1], args[2])?;
                let term = self.change_of(a, at, here, args[3])?;
                self.steps_of(product, term, |m, x, y| m.step(here, Bin::Add, x, y))
            }
            Op::Call(f, args) if self.funcs[f as usize].name == "dx.op.unary.f32" => {
                let x = self.change_of(a, at, here, args[1])?;
                match self.int_k(args[0]).map(|k| k.1) {
                    Some(FRC) => x,
                    Some(FABS) => {
                        let zero = self.f32(0);
                        let below = self.cmp(here, pred::OLT, args[1], zero);
                        self.steps_of(x, none, |m, x, zero| {
                            let less = m.step(here, Bin::Sub, zero, x);
                            m.pick(here, below, less, x)
                        })
                    }
                    Some(SATURATE) => {
                        // (between the limits its value is the one it had)
                        let within = self.cmp(here, pred::OEQ, v, args[1]);
                        self.steps_of(x, none, |m, x, zero| m.pick(here, within, x, zero))
                    }
                    _ => none,
                }
            }
            Op::Call(f, args) if self.funcs[f as usize].name == "dx.op.binary.f32" => {
                match self.int_k(args[0]).map(|k| k.1) {
                    Some(FMAX | FMIN) => {
                        let first = self.cmp(here, pred::OEQ, v, args[1]);
                        self.picked(a, at, here, first, args[1], args[2])?
                    }
                    _ => none,
                }
            }
            _ => none,
        };
        Some(made)
    }

    fn is_fmad(&self, f: u32, args: &[V]) -> bool {
        self.funcs[f as usize].name == "dx.op.tertiary.f32"
            && self.int_k(args[0]).map(|k| k.1) == Some(FMAD)
    }

    /// `op` across and down on two changes.
    fn steps_of(
        &mut self,
        x: Change,
        y: Change,
        mut op: impl FnMut(&mut Self, V, V) -> V,
    ) -> Change {
        Change {
            by: [0, 1].map(|way| op(self, x.by[way], y.by[way])),
            known: x.known || y.known,
        }
    }

    /// The change of `x y`: `x' y + y' x`.
    fn product(&mut self, a: &mut Above, at: usize, here: usize, x: V, y: V) -> Option<Change> {
        let changes = [
            self.change_of(a, at, here, x)?,
            self.change_of(a, at, here, y)?,
        ];
        let [x, y] = [x, y].map(|v| self.as_float(here, v));
        Some(self.steps_of(changes[0], changes[1], |m, dx, dy| {
            let (dx, dy) = (m.step(here, Bin::Mul, dx, y), m.step(here, Bin::Mul, dy, x));
            m.step(here, Bin::Add, dx, dy)
        }))
    }

    /// The change of the way `c` picks, `x` where it holds.
    fn picked(
        &mut self,
        a: &mut Above,
        at: usize,
        here: usize,
        c: V,
        x: V,
        y: V,
    ) -> Option<Change> {
        let (x, y) = (
            self.change_of(a, at, here, x)?,
            self.change_of(a, at, here, y)?,
        );
        Some(self.steps_of(x, y, |m, x, y| m.pick(here, c, x, y)))
    }

    fn pick(&mut self, block: usize, c: V, x: V, y: V) -> V {
        if x == y {
            x
        } else {
            self.select(block, c, x, y)
        }
    }

    /// `op` of two changes, or of one and a factor: nothing to do for a change that is none.
    fn step(&mut self, block: usize, op: Bin, x: V, y: V) -> V {
        let none = self.f32(0);
        match op {
            Bin::Add if x == none => y,
            Bin::Add | Bin::Sub if y == none => x,
            Bin::Mul | Bin::SDiv if x == none => none,
            _ => self.bin(block, op, x, y),
        }
    }

    /// `changes` of `coordinates` as they are used at the end of block `here`: the card's own where
    /// it has any, which is where the whole quad is there; so nothing moves there.
    fn card_first(&mut self, here: usize, coordinates: &[V], changes: &mut [Change]) {
        let (float, zero) = (self.float(), self.f32(0));
        let card: Vec<[V; 2]> = coordinates
            .iter()
            .map(|&v| {
                COARSE.map(|code| {
                    self.emit_dx_op(here, "unary.f32", Attr::ReadNone, float, code, &[v])
                })
            })
            .collect();
        let mut any = None;
        for &x in card.iter().flatten() {
            let some = self.cmp(here, pred::UNE, x, zero);
            any = Some(match any {
                Some(any) => self.bin(here, Bin::Or, any, some),
                None => some,
            });
        }
        let any = any.expect("a read has a coordinate");
        for (change, card) in changes.iter_mut().zip(card) {
            change.by = [0, 1].map(|way| self.select(here, any, card[way], change.by[way]));
        }
    }

    /// The rewrite of the module's notes; how many reads changed.
    pub(crate) fn layer_gradients(&mut self) -> usize {
        if self.blocks.is_empty() {
            return 0;
        }
        let reached = self.reached();
        let tree = self.dominator_tree();
        let (split, pixels) = self.split_quad_blocks(&reached, &tree);
        let reads = self.split_reads(&reached, &split);
        if reads.is_empty() {
            return 0;
        }
        let mut changed = 0;
        let done = self.checked_rewrite(|m| {
            changed = m.rewrite_reads(&reads, &reached, &split, tree, pixels);
            changed > 0
        });
        // (a function declared and not called is refused: a read's of before, or one of a read
        // that stayed)
        self.drop_unused_functions();
        if done { changed } else { 0 }
    }

    fn rewrite_reads(
        &mut self,
        reads: &[Read],
        reached: &[bool],
        split: &[bool],
        tree: Tree,
        pixels: Vec<bool>,
    ) -> usize {
        let mut home = vec![usize::MAX; self.insts.len()];
        for (b, block) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in block.phis.iter().chain(&block.body) {
                home[i as usize] = b;
            }
        }
        let mut a = Above {
            tree,
            home,
            pixels,
            taken: HashMap::default(),
            steps: HashMap::default(),
            joined: HashMap::default(),
            read: 0,
            from: 0,
            ends: false,
        };
        let mut changed = 0;
        for read in reads {
            // The nearest block above that every pixel of the read's quad runs.
            let mut at = read.block;
            while split[at] && at != 0 {
                at = a.tree.idom[at];
            }
            if split[at] {
                continue;
            }
            (a.read, a.from, a.ends) = (read.block, self.insts.len(), false);
            let marks: Vec<_> = self
                .blocks
                .iter()
                .map(|b| (b.phis.len(), b.body.len()))
                .collect();
            let done = self.read_by_gradients(&mut a, read, at);
            if done {
                changed += 1;
                continue;
            }
            // (what was made for it goes)
            for (block, (phis, body)) in self.blocks.iter_mut().zip(marks) {
                block.phis.truncate(phis);
                block.body.truncate(body);
            }
            self.insts.truncate(a.from);
            let before = |v: &V| !matches!(v, V::Inst(i) if *i as usize >= a.from);
            a.taken.retain(|_, v| v.iter().all(before));
            a.steps.retain(|_, v| v.by.iter().all(before));
            a.joined.retain(|_, v| v.by.iter().all(before));
        }
        changed
    }

    /// Makes the read one by gradients, its changes from the end of block `at`; whether it could.
    fn read_by_gradients(&mut self, a: &mut Above, read: &Read, at: usize) -> bool {
        let Op::Call(function, args) = &self.insts[read.id as usize].op else {
            unreachable!("a read is a call")
        };
        let (function, args) = (*function, args.clone());
        let Some(width) = self.view_kind(args[VIEW]).and_then(gradient_width) else {
            return false;
        };
        let here = read.block;
        let coordinates = &args[COORDINATES..COORDINATES + width];
        // (made at the end of the read's block, then put right before it)
        let start = self.blocks[here].body.len();
        let mut changes = Vec::with_capacity(3);
        for &v in coordinates {
            let Some(change) = self.change_of(a, at, here, v) else {
                return false;
            };
            changes.push(change);
        }
        if !changes.iter().any(|x| x.known) {
            return false;
        }
        self.card_first(here, coordinates, &mut changes);
        let float = self.float();
        let mut by: Vec<[V; 2]> = changes.iter().map(|x| x.by).collect();
        if read.code == SAMPLE_BIAS && args[BIAS] != self.f32(0) {
            let bias = self.emit_dx_op(
                here,
                "unary.f32",
                Attr::ReadNone,
                float,
                EXP2,
                &[args[BIAS]],
            );
            for v in by.iter_mut().flatten() {
                *v = self.step(here, Bin::Mul, *v, bias);
            }
        }
        let undef = self.undef(float);
        by.resize(3, [undef; 2]);
        let mut with = args[VIEW..BIAS].to_vec();
        with.extend(
            [0, 1]
                .into_iter()
                .flat_map(|way| by.iter().map(move |v| v[way])),
        );
        with.push(args[args.len() - 1]);
        let texel = self.insts[read.id as usize].ty;
        let suffix = match self.funcs[function as usize].name.rsplit('.').next() {
            Some("f16") => "sampleGrad.f16",
            _ => "sampleGrad.f32",
        };
        let made = self.emit_dx_op(here, suffix, Attr::ReadOnly, texel, SAMPLE_GRAD, &with);
        // The read keeps its place and its number, which the uses of its components name.
        let V::Inst(made) = made else {
            unreachable!("a call is an instruction")
        };
        let body = &mut self.blocks[here].body;
        let mut steps = body.split_off(start);
        steps.pop();
        let place = body
            .iter()
            .position(|&i| i == read.id)
            .expect("the read is in its block");
        body.splice(place..place, steps);
        self.insts[read.id as usize].op = self.insts[made as usize].op.clone();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::shader::Shader;

    /// A pixel program under construction: four inputs of its pixel, a view, a sampler.
    struct Made {
        s: Shader,
        input: [V; 4],
        view: V,
        sampler: V,
    }

    impl Made {
        fn new(kind: u32) -> Self {
            let mut s = Shader::new(true);
            let (float, entry) = (s.t.f32, s.entry);
            let (zero, undef) = (s.m.i32(0), s.m.undef(s.t.i32));
            let input = [0u8, 1, 2, 3].map(|c| {
                let column = s.m.i8(c);
                s.op(
                    entry,
                    "loadInput.f32",
                    Attr::ReadNone,
                    float,
                    4,
                    &[zero, zero, column, undef],
                )
            });
            let view = s.heap_handle(entry, zero, false, false, (kind, 1033));
            let sampler = s.sampler_handle(entry, 0);
            Self {
                s,
                input,
                view,
                sampler,
            }
        }

        /// A read at `at` in `block`, with a bias or without; its first component joins `sum`.
        fn read(&mut self, block: usize, view: V, at: &[V], bias: Option<V>, sum: &mut V) -> V {
            let s = &mut self.s;
            let (zero, undef_i, undef) = (s.m.i32(0), s.m.undef(s.t.i32), s.m.undef(s.t.f32));
            let mut args = vec![view, self.sampler];
            args.extend((0..4).map(|k| at.get(k).copied().unwrap_or(undef)));
            args.extend([zero, zero, undef_i]);
            args.extend(bias);
            args.push(undef);
            let (name, code) = if bias.is_some() {
                ("sampleBias.f32", 61)
            } else {
                ("sample.f32", 60)
            };
            let read = s.op(block, name, Attr::ReadOnly, s.t.res_ret, code, &args);
            let texel = s.m.extract(block, read, 0);
            *sum = s.m.bin(block, Bin::Add, *sum, texel);
            read
        }

        /// From `above`, a branch on `test`: the block behind it, and where both ways meet.
        fn branch(&mut self, above: usize, test: V) -> (usize, usize) {
            let (arm, next) = (self.s.m.new_block(), self.s.m.new_block());
            self.s.m.terminate(above, Term::CondBr(test, arm, next));
            (arm, next)
        }

        fn over(&mut self, block: usize, v: V, limit: f32) -> V {
            let limit = self.s.m.f32(limit.to_bits());
            self.s.m.cmp(block, pred::OGT, v, limit)
        }

        /// The value of `inside` past the branch of `above` to `arm`, `before` where it is not taken.
        fn joined(&mut self, next: usize, above: usize, before: V, arm: usize, inside: V) -> V {
            let float = self.s.t.f32;
            let joined = self.s.m.phi(next, float);
            self.s
                .m
                .set_phi(joined, vec![(before, above), (inside, arm)]);
            joined
        }

        fn end(&mut self, block: usize, out: V) {
            let s = &mut self.s;
            let place = [s.m.i32(0), s.m.i32(0), s.m.i8(0)];
            s.op(
                block,
                "storeOutput.f32",
                Attr::NoUnwind,
                s.t.void,
                5,
                &[place[0], place[1], place[2], out],
            );
            s.m.terminate(block, Term::Ret);
            s.m.verify_after("the program");
        }

        fn call(&self, v: V) -> (&str, &[V]) {
            let V::Inst(i) = v else { return ("", &[]) };
            match &self.s.m.insts[i as usize].op {
                Op::Call(f, args) => (self.s.m.funcs[*f as usize].name.as_str(), args),
                _ => ("", &[]),
            }
        }

        fn block_of(&self, v: V) -> Option<usize> {
            let V::Inst(i) = v else { return None };
            self.s
                .m
                .blocks
                .iter()
                .position(|b| b.phis.contains(&i) || b.body.contains(&i))
        }

        fn op(&self, v: V) -> Op {
            let V::Inst(i) = v else { panic!("{v:?}") };
            self.s.m.insts[i as usize].op.clone()
        }

        /// The changes made for a read across (`way` 0) or down (1), one per coordinate, each behind
        /// the card's own of that coordinate wherever the card has any.
        fn gradients(&self, read: V, way: usize, width: usize) -> Vec<V> {
            let (name, args) = self.call(read);
            assert_eq!((name, args.len()), ("dx.op.sampleGrad.f32", 17));
            let undef = &args[10 + 3 * way + width..13 + 3 * way];
            assert!(undef.iter().all(|&v| self.s.m.is_undef(v)));
            let block = self.block_of(read);
            let made = (0..width).map(|k| {
                let mut gradient = args[10 + 3 * way + k];
                // (a bias multiplies them)
                if let Op::Bin(Bin::Mul, own, by, _) = self.op(gradient)
                    && self.call(by).0 == "dx.op.unary.f32"
                {
                    gradient = own;
                }
                let Op::Select(any, card, made) = self.op(gradient) else {
                    panic!("no choice")
                };
                let (name, of) = self.call(card);
                assert_eq!((name, of[1]), ("dx.op.unary.f32", args[COORDINATES + k]));
                let code = self.s.m.int_k(of[0]).map(|k| k.1);
                assert_eq!(code, Some(u64::from(COARSE[way])));
                let (mut asked, mut left) = (Vec::new(), vec![any]);
                while let Some(v) = left.pop() {
                    match self.op(v) {
                        Op::Bin(Bin::Or, a, b, _) => left.extend([a, b]),
                        Op::Cmp(pred::UNE, a, b) if self.s.m.float_bits(b) == Some(0) => {
                            asked.push(a)
                        }
                        other => panic!("{other:?}"),
                    }
                }
                assert_eq!((asked.len(), asked.contains(&card)), (2 * width, true));
                assert!(
                    [card, args[10 + 3 * way + k]]
                        .iter()
                        .all(|&v| self.block_of(v) == block)
                );
                made
            });
            made.collect()
        }

        /// `v` is the change across (`way` 0) or down of a value; the value and its block.
        fn change(&self, v: V, way: usize) -> (V, Option<usize>) {
            let V::Inst(i) = v else { panic!("{v:?}") };
            let Op::Bin(Bin::Sub, there, first, _) = self.s.m.insts[i as usize].op else {
                panic!("no change: {:?}", self.s.m.insts[i as usize].op)
            };
            let [(of, lane), (same, zero)] = [there, first].map(|v| {
                let (name, args) = self.call(v);
                assert_eq!(name, "dx.op.quadReadLaneAt.f32");
                (args[1], self.s.m.int_k(args[2]).map(|k| k.1))
            });
            assert_eq!((of, lane, zero), (same, Some(way as u64 + 1), Some(0)));
            (of, self.block_of(v))
        }
    }

    /// Two pairs of coordinates that join above four layers, each behind a branch its pixel's own
    /// weight decides, each reading at the pair a pixel's own test picks and at a multiple of it.
    #[test]
    fn layers_read_with_changes_made_where_their_coordinates_join() {
        let mut p = Made::new(2);
        let entry = p.s.entry;
        let [x, y, z, w] = p.input;
        let test = p.over(entry, z, 0.5);
        let (left, right, join) = (p.s.m.new_block(), p.s.m.new_block(), p.s.m.new_block());
        p.s.m.terminate(entry, Term::CondBr(test, left, right));
        let arms = [left, right].map(|b| {
            let by = p.s.m.f32(if b == left { 0.25f32 } else { 0.75 }.to_bits());
            let made = [x, y].map(|v| p.s.m.bin(b, Bin::Mul, v, by));
            p.s.m.terminate(b, Term::Br(join));
            made
        });
        let float = p.s.t.f32;
        let pair = [0, 1].map(|k| {
            let phi = p.s.m.phi(join, float);
            p.s.m
                .set_phi(phi, vec![(arms[0][k], left), (arms[1][k], right)]);
            phi
        });
        let (three, mut sum, mut at) = (p.s.m.f32(3.0f32.to_bits()), p.s.m.f32(0), join);
        let mut reads = Vec::new();
        for k in 0..4 {
            let has = p.over(at, p.input[k], 0.25);
            let (arm, next) = p.branch(at, has);
            let first = p.over(arm, w, 0.5);
            let picked = [(pair[0], x), (pair[1], y)].map(|(a, b)| p.s.m.select(arm, first, a, b));
            let mut inside = sum;
            let own = p.read(arm, p.view, &picked, None, &mut inside);
            let tiled = picked.map(|v| p.s.m.bin(arm, Bin::Mul, v, three));
            let far = p.read(arm, p.view, &tiled, None, &mut inside);
            p.s.m.terminate(arm, Term::Br(next));
            sum = p.joined(next, at, sum, arm, inside);
            reads.push((arm, at, own, far));
            at = next;
        }
        p.end(at, sum);
        assert_eq!(p.s.m.layer_gradients(), 8);
        p.s.m.verify_after("layer_gradients");
        for (arm, above, own, far) in reads {
            assert_eq!((p.block_of(own), p.block_of(far)), (Some(arm), Some(arm)));
            for way in 0..2 {
                let changes = p.gradients(own, way, 2);
                for (k, &v) in changes.iter().enumerate() {
                    // Of both, taken where the branch is decided, picked as the coordinates are.
                    let Op::Select(_, a, b) = p.op(v) else {
                        panic!("no pick")
                    };
                    for (change, of) in [(a, pair[k]), (b, [x, y][k])] {
                        assert_eq!(p.change(change, way), (of, Some(above)));
                    }
                }
                // The multiple's are the same ones, multiplied beside the read.
                for (v, near) in p.gradients(far, way, 2).into_iter().zip(changes) {
                    let Op::Bin(Bin::Mul, change, by, _) = p.op(v) else {
                        panic!("no step")
                    };
                    assert_eq!((change, by, p.block_of(v)), (near, three, Some(arm)));
                }
            }
        }
        assert_eq!(p.s.m.layer_gradients(), 0, "a second time");
    }

    /// Every step from coordinates above to one behind the branch, and what is not a step.
    #[test]
    fn changes_follow_the_steps_that_made_the_coordinate() {
        let mut p = Made::new(2);
        let entry = p.s.entry;
        let [x, y, z, w] = p.input;
        let has = p.over(entry, z, 0.5);
        let (arm, next) = p.branch(entry, has);
        // (alike in the quad: the texture's first level read at a place of its own)
        let (zero, half, two) = (
            p.s.m.f32(0),
            p.s.m.f32(0.5f32.to_bits()),
            p.s.m.f32(2.0f32.to_bits()),
        );
        let mut sum = zero;
        let (undef, none, whole) = (p.s.m.undef(p.s.t.f32), p.s.m.undef(p.s.t.i32), p.s.m.i32(0));
        let place = [
            p.view, p.sampler, half, half, undef, undef, whole, whole, none, zero,
        ];
        let texel = p.s.op(
            arm,
            "sampleLevel.f32",
            Attr::ReadOnly,
            p.s.t.res_ret,
            62,
            &place,
        );
        let by = p.s.m.extract(arm, texel, 1);
        let alike = p.over(arm, by, 0.5);
        let step = |p: &mut Made, op, a, b| p.s.m.bin(arm, op, a, b);
        let scaled = step(&mut p, Bin::Mul, by, x);
        let moved = step(&mut p, Bin::Sub, scaled, y);
        let shared = step(&mut p, Bin::SDiv, y, by);
        let code = p.s.m.i32(46);
        let mad = p.s.op(
            arm,
            "tertiary.f32",
            Attr::ReadNone,
            p.s.t.f32,
            46,
            &[x, by, shared],
        );
        assert_eq!(p.call(mad).1[0], code);
        let picked = p.s.m.select(arm, alike, x, half);
        let bent = step(&mut p, Bin::Mul, x, y);
        let first = p.read(arm, p.view, &[moved, mad], None, &mut sum);
        let second = p.read(arm, p.view, &[picked, bent], None, &mut sum);
        let third = p.read(arm, p.view, &[x, half], Some(two), &mut sum);
        p.s.m.terminate(arm, Term::Br(next));
        let out = p.joined(next, entry, zero, arm, sum);
        let _ = w;
        p.end(next, out);
        assert_eq!(p.s.m.layer_gradients(), 3);
        p.s.m.verify_after("layer_gradients");
        for way in 0..2 {
            let of = |v: V| {
                let (of, block) = p.change(v, way);
                assert_eq!(block, Some(entry));
                of
            };
            let both = |v: V, op: Bin| match p.op(v) {
                Op::Bin(is, a, b, _) if is == op => (a, b),
                other => panic!("{other:?}"),
            };
            // x by - y, and x by + y / by
            let g = p.gradients(first, way, 2);
            let (a, b) = both(g[0], Bin::Sub);
            let (a, k) = both(a, Bin::Mul);
            assert_eq!((of(a), k, of(b)), (x, by, y));
            let (a, b) = both(g[1], Bin::Add);
            let ((a, k), (b, l)) = (both(a, Bin::Mul), both(b, Bin::SDiv));
            assert_eq!((of(a), k, of(b), l), (x, by, y, by));
            // x or what does not change, by a test; x y
            let g = p.gradients(second, way, 2);
            let Op::Select(c, a, b) = p.op(g[0]) else {
                panic!("no pick")
            };
            assert_eq!((c, of(a), b), (alike, x, zero));
            let (a, b) = both(g[1], Bin::Add);
            let ((a, k), (b, l)) = (both(a, Bin::Mul), both(b, Bin::Mul));
            assert_eq!((of(a), k, of(b), l), (x, y, y, x));
            // x, twice as far apart for each level of the bias
            let g = p.gradients(third, way, 2);
            assert_eq!((of(g[0]), g[1]), (x, zero));
        }
        let (_, args) = p.call(third);
        for &v in args[10..12].iter().chain(&args[13..15]) {
            let Op::Bin(Bin::Mul, _, by, _) = p.op(v) else {
                panic!("no bias")
            };
            assert_eq!(
                (p.s.m.int_k(p.call(by).1[0]).map(|k| k.1), p.call(by).1[1]),
                (Some(21), two)
            );
        }
    }

    #[test]
    fn every_other_read_keeps_the_level_it_takes_itself() {
        for what in [
            "every pixel",
            "the wave",
            "the quad",
            "a loop",
            "memory",
            "a view of no known shape",
        ] {
            let mut p = Made::new(2);
            let entry = p.s.entry;
            let [x, y, z, w] = p.input;
            let (zero, half) = (p.s.m.f32(0), p.s.m.f32(0.5f32.to_bits()));
            let mut sum = zero;
            let own = p.over(entry, z, 0.5);
            let test = match what {
                "the wave" => {
                    p.s.op(entry, "waveAnyTrue", Attr::NoUnwind, p.s.t.i1, 113, &[own])
                }
                "the quad" => {
                    let mut quad = zero;
                    for lane in 0..4 {
                        let lane = p.s.m.i32(lane);
                        let z = p.s.op(
                            entry,
                            "quadReadLaneAt.f32",
                            Attr::NoUnwind,
                            p.s.t.f32,
                            122,
                            &[z, lane],
                        );
                        quad = p.s.m.bin(entry, Bin::Add, quad, z);
                    }
                    p.over(entry, quad, 0.5)
                }
                _ => own,
            };
            if what == "every pixel" {
                p.read(entry, p.view, &[x, y], None, &mut sum);
                p.end(entry, sum);
            } else {
                let (arm, next) = p.branch(entry, test);
                let unknown = p.s.m.undef(p.s.t.handle);
                let mut from = arm;
                match what {
                    "a loop" => {
                        from = p.s.m.new_block();
                        p.s.m.terminate(arm, Term::Br(from));
                        let at = p.s.m.phi(from, p.s.t.f32);
                        let on = p.s.m.bin(from, Bin::Mul, at, half);
                        p.s.m.set_phi(at, vec![(x, arm), (on, from)]);
                        let all = p.s.m.phi(from, p.s.t.f32);
                        let mut inside = all;
                        p.read(from, p.view, &[at, y], None, &mut inside);
                        p.s.m.set_phi(all, vec![(zero, arm), (inside, from)]);
                        let more = p.s.m.cmp(from, pred::OGT, on, w);
                        p.s.m.terminate(from, Term::CondBr(more, from, next));
                        sum = inside;
                    }
                    "memory" => {
                        let (undef, none, whole) =
                            (p.s.m.undef(p.s.t.f32), p.s.m.undef(p.s.t.i32), p.s.m.i32(0));
                        let place = [
                            p.view, p.sampler, x, y, undef, undef, whole, whole, none, zero,
                        ];
                        let texel = p.s.op(
                            arm,
                            "sampleLevel.f32",
                            Attr::ReadOnly,
                            p.s.t.res_ret,
                            62,
                            &place,
                        );
                        let bent = p.s.m.extract(arm, texel, 0);
                        p.read(arm, p.view, &[bent, half], None, &mut sum);
                    }
                    "a view of no known shape" => {
                        p.read(arm, unknown, &[x, y], None, &mut sum);
                    }
                    _ => {
                        p.read(arm, p.view, &[x, y], None, &mut sum);
                    }
                }
                if from == arm {
                    p.s.m.terminate(arm, Term::Br(next));
                }
                let out = p.joined(next, entry, zero, from, sum);
                p.end(next, out);
            }
            let before = p.s.m.print_ir();
            assert_eq!(p.s.m.layer_gradients(), 0, "{what}");
            assert!(p.s.m.print_ir() == before, "{what}");
        }
    }

    /// A read's texel at a level of its own, which no block above can have.
    fn texel(p: &mut Made, block: usize, at: [V; 2]) -> V {
        let (undef, none) = (p.s.m.undef(p.s.t.f32), p.s.m.undef(p.s.t.i32));
        let (whole, zero) = (p.s.m.i32(0), p.s.m.f32(0));
        let place = [
            p.view, p.sampler, at[0], at[1], undef, undef, whole, whole, none, zero,
        ];
        let ret = p.s.t.res_ret;
        let read =
            p.s.op(block, "sampleLevel.f32", Attr::ReadOnly, ret, 62, &place);
        p.s.m.extract(block, read, 0)
    }

    /// A factor each pixel reads for itself: the changes are those above times its own where the
    /// card has none, and the card's where it has some, which is where the quad is whole.
    #[test]
    fn a_factor_of_the_pixels_own_counts_where_the_card_has_no_changes() {
        let mut p = Made::new(2);
        let entry = p.s.entry;
        let [x, y, z, _] = p.input;
        let has = p.over(entry, z, 0.5);
        let (arm, next) = p.branch(entry, has);
        let by = texel(&mut p, arm, [x, y]);
        let u = p.s.m.bin(arm, Bin::Mul, x, by);
        let zero = p.s.m.f32(0);
        let mut sum = zero;
        let read = p.read(arm, p.view, &[u, y], None, &mut sum);
        p.s.m.terminate(arm, Term::Br(next));
        let out = p.joined(next, entry, zero, arm, sum);
        p.end(next, out);
        assert_eq!(p.s.m.layer_gradients(), 1);
        p.s.m.verify_after("layer_gradients");
        for way in 0..2 {
            let g = p.gradients(read, way, 2);
            let Op::Bin(Bin::Mul, change, k, _) = p.op(g[0]) else {
                panic!("no step")
            };
            assert_eq!((p.change(change, way), k), ((x, Some(entry)), by));
            assert_eq!(p.change(g[1], way), (y, Some(entry)));
        }
    }

    /// A coordinate a loop moves by texels of its own: its change joins as it does.
    #[test]
    fn a_coordinate_a_loop_makes_changes_as_the_loop_goes() {
        let mut p = Made::new(2);
        let entry = p.s.entry;
        let [x, y, z, w] = p.input;
        let has = p.over(entry, z, 0.5);
        let (arm, next) = p.branch(entry, has);
        let (head, turn, out) = (p.s.m.new_block(), p.s.m.new_block(), p.s.m.new_block());
        p.s.m.terminate(arm, Term::Br(head));
        let float = p.s.t.f32;
        let u = p.s.m.phi(head, float);
        let on = p.s.m.cmp(head, pred::OGT, u, w);
        p.s.m.terminate(head, Term::CondBr(on, turn, out));
        let moved = texel(&mut p, turn, [u, y]);
        let moved = p.s.m.bin(turn, Bin::Sub, u, moved);
        p.s.m.set_phi(u, vec![(x, arm), (moved, turn)]);
        p.s.m.terminate(turn, Term::Br(head));
        let zero = p.s.m.f32(0);
        let mut sum = zero;
        let read = p.read(out, p.view, &[u, y], None, &mut sum);
        p.s.m.terminate(out, Term::Br(next));
        let all = p.joined(next, entry, zero, out, sum);
        p.end(next, all);
        assert_eq!(p.s.m.layer_gradients(), 1);
        p.s.m.verify_after("layer_gradients");
        for way in 0..2 {
            let joined = p.gradients(read, way, 2)[0];
            assert_eq!(p.block_of(joined), Some(head));
            let Op::Phi(ways) = p.op(joined) else {
                panic!("no join")
            };
            // (a texel's own change is taken for none)
            assert_eq!(ways[1], (joined, turn));
            assert_eq!(
                (p.change(ways[0].0, way), ways[0].1),
                ((x, Some(entry)), arm)
            );
        }
    }

    /// A choice joined inside the branch: the changes join as it does.
    #[test]
    fn the_changes_of_a_choice_behind_the_branch_join_as_it_does() {
        let mut p = Made::new(7);
        let entry = p.s.entry;
        let [x, y, z, w] = p.input;
        let has = p.over(entry, z, 0.5);
        let (arm, next) = p.branch(entry, has);
        let test = p.over(arm, w, 0.5);
        let (a, b, join) = (p.s.m.new_block(), p.s.m.new_block(), p.s.m.new_block());
        p.s.m.terminate(arm, Term::CondBr(test, a, b));
        p.s.m.terminate(a, Term::Br(join));
        p.s.m.terminate(b, Term::Br(join));
        let float = p.s.t.f32;
        let u = p.s.m.phi(join, float);
        p.s.m.set_phi(u, vec![(y, b), (x, a)]);
        let zero = p.s.m.f32(0);
        let mut sum = zero;
        let read = p.read(join, p.view, &[u, y, w], None, &mut sum);
        p.s.m.terminate(join, Term::Br(next));
        let out = p.joined(next, entry, zero, join, sum);
        p.end(next, out);
        assert_eq!(p.s.m.layer_gradients(), 1);
        p.s.m.verify_after("layer_gradients");
        for way in 0..2 {
            let g = p.gradients(read, way, 2);
            assert_eq!(p.block_of(g[0]), Some(join));
            let Op::Phi(ways) = p.op(g[0]) else {
                panic!("no join")
            };
            let of: Vec<_> = ways
                .iter()
                .map(|&(v, from)| (p.change(v, way), from))
                .collect();
            assert_eq!(of, [((y, Some(entry)), b), ((x, Some(entry)), a)]);
            assert_eq!(p.change(g[1], way).0, y);
        }
    }

    /// A value combined over its quad, by reads at the four lanes or by exchanges, is the
    /// quad's own; three lanes, or two values, are not.
    #[test]
    fn quad_reductions_are_the_quads() {
        let Made { mut s, input, .. } = Made::new(2);
        let (i32t, entry) = (s.t.i32, s.entry);
        let x = s.m.cast(entry, Cast::FpToUi, input[0], i32t);
        let other = s.m.cast(entry, Cast::FpToUi, input[1], i32t);
        let lane = |s: &mut Shader, v: V, k: u32| {
            let k = s.m.i32(k);
            s.op(
                entry,
                "quadReadLaneAt.i32",
                Attr::NoUnwind,
                i32t,
                122,
                &[v, k],
            )
        };
        let swap = |s: &mut Shader, v: V, d: u8| {
            let d = s.m.i8(d);
            s.op(entry, "quadOp.i32", Attr::NoUnwind, i32t, 123, &[v, d])
        };
        // x | lane 0 | lane 1 | lane 2 | lane 3
        let mut all = x;
        for k in 0..4 {
            let r = lane(&mut s, x, k);
            all = s.m.bin(entry, Bin::Or, all, r);
        }
        // the same without lane 3, and with lane 3 of another value
        let mut three = x;
        for k in 0..3 {
            let r = lane(&mut s, x, k);
            three = s.m.bin(entry, Bin::Or, three, r);
        }
        let r = lane(&mut s, other, 3);
        let mixed = s.m.bin(entry, Bin::Or, three, r);
        // (x + across x) + its own across y
        let sx = swap(&mut s, x, 0);
        let y = s.m.bin(entry, Bin::Add, x, sx);
        let sy = swap(&mut s, y, 1);
        let pairs = s.m.bin(entry, Bin::Add, y, sy);
        // (x + across x) + its own across x again: still two lanes
        let sx2 = swap(&mut s, y, 0);
        let twice = s.m.bin(entry, Bin::Add, y, sx2);
        assert!(s.m.quad_reduction(all));
        assert!(s.m.quad_reduction(pairs));
        for not in [three, mixed, twice, y] {
            assert!(!s.m.quad_reduction(not));
        }
    }

    #[test]
    fn gradient_widths_follow_the_view_kind() {
        assert_eq!(
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(gradient_width),
            [
                Some(1),
                Some(2),
                None,
                Some(3),
                Some(3),
                Some(1),
                Some(2),
                None,
                Some(3),
                None
            ]
        );
    }

    /// A pixel program of the console's, written by hand: a texel gives two pairs of coordinates to
    /// the pixels right of `s4` (the others have two of their own), each pixel picks one, and two
    /// layers, each behind an `s_and_saveexec_b32` of its own, read two components there.
    fn two_layers_ps() -> Vec<u8> {
        use crate::emit::container::SigElement;
        use crate::emit::{lower, validator::Validator};
        use crate::native::{
            HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
        };
        use crate::{io, ir, resource, structure};
        const VCC: u32 = 106;
        const EXEC: u32 = 126;
        const LESS: u32 = 0x001;
        let vop1 = |op: u32, to: u32, from: u32| 0x7E00_0000 | to << 17 | op << 9 | from;
        let vop2 = |op: u32, to: u32, a: u32, b: u32| op << 25 | to << 17 | b << 9 | a;
        let vopc = |op: u32, a: u32, b: u32| 0x7C00_0000 | op << 17 | b << 9 | a;
        let sop1 = |op: u32, to: u32, from: u32| 0xBE80_0000 | to << 16 | op << 8 | from;
        let sample = |op: u32, mask: u32, to: u32, at: u32| {
            [
                0x3C << 26 | op << 18 | mask << 8 | 1 << 3,
                6 << 21 | 4 << 16 | to << 8 | at,
            ]
        };
        let (save, back) = (0x03c, 0x003); // s_and_saveexec_b32, s_mov_b32
        let past = |words: usize| 0xBF80_0000 | 0x008 << 16 | words as u32; // s_cbranch_execz
        let mut w = vec![sop1(back, 1, 128)]; // s1 = 0
        w.extend([0x3D << 26 | 0x03 << 18 | 16 << 6, 125 << 25]); // s_load_dwordx8 s[16:23], s[0:1], 0
        w.extend([0x3D << 26 | 0x02 << 18 | 24 << 6, 125 << 25 | 32]); // s_load_dwordx4 s[24:27], s[0:1], 32
        // v2 to v5: the pixel's place (v0, v1), once as it is and once by s5
        w.extend([
            vop1(1, 2, 256),
            vop1(1, 3, 257),
            vop2(0x008, 4, 5, 0),
            vop2(0x008, 5, 5, 1),
        ]);
        w.extend([vopc(LESS, 4, 0), sop1(save, 10, VCC)]); // v_cmp_lt_f32 vcc, s4, v0
        w.push(past(2));
        w.extend(sample(0x27, 0xF, 2, 0)); // image_sample_lz v[2:5], v[0:1]
        w.push(sop1(back, EXEC, 10));
        w.extend([vopc(LESS, 4, 1), sop1(back, 11, VCC)]); // the pick, s11: s4 < v1
        w.extend([vop1(1, 8, 128), vop1(1, 9, 128)]); // v8 = v9 = 0
        for test in [6, 7] {
            w.extend([vopc(LESS, test, 0), sop1(save, 12, VCC)]);
            w.push(past(2 + 2 + 2 + 2));
            for (to, far, near) in [(6, 4, 2), (7, 5, 3)] {
                w.extend([0xD501_0000 | to, 11 << 18 | (256 + near) << 9 | (256 + far)]); // v_cndmask_b32
            }
            w.extend(sample(0x20, 0x3, 6, 6)); // image_sample v[6:7], v[6:7]
            w.extend([vop2(0x003, 8, 256 + 6, 8), vop2(0x003, 9, 256 + 7, 9)]); // v8 += v6, v9 += v7
            w.push(sop1(back, EXEC, 12));
        }
        w.extend([0xF800_180F, 0x0908_0908, 0xBF81_0000]); // exp mrt0 v8, v9, v8, v9; s_endpgm
        let param = |root, sgprs, user_data, slot| RootParam {
            root,
            table_offset_dwords: 0,
            sgprs,
            base_register: 0,
            user_data,
            slot,
        };
        let used = |kind, table_offset_dwords, dwords| UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords,
            lower_bound: 0,
            stride: 0,
            dwords,
            user_data: 0,
            slot: 1,
        };
        let native = NativeProgram {
            stage: HwStage::Ps,
            wave64: false,
            vgprs: 12,
            layout: vec![
                param(RootType::Table, 1, 0, 1),
                param(RootType::Constants, 4, 4, 0),
            ],
            used: vec![
                used(ResourceType::Srv, 0, 8),
                used(ResourceType::Sampler, 8, 4),
            ],
            io: StageIo::Ps {
                inputs: Vec::new(),
                input_addr: 0x300,
                db_shader_control: 0,
                cb_shader_mask: 0xf,
                patches: Vec::new(),
            },
            code: w.iter().flat_map(|w: &u32| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res =
            resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let raised = io::raise(&p, &native).expect("io::raise");
        let element = |name: &str, kind, interp| SigElement {
            name: name.into(),
            index: 0,
            kind,
            comp: 9,
            interp,
            row: Some(0),
            col: 0,
            cols: 4,
            usage: 15,
            half: false,
        };
        let mut dxil = lower::lower(&lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &raised,
            res: &res,
            inputs: vec![element("SV_Position", 3, 4)],
            outputs: vec![element("SV_Target", 16, 0)],
            prims: Vec::new(),
            mesh_stride: 0,
        })
        .expect("lower")
        .dxil;
        if let Ok(mut v) = Validator::load(Validator::default_path().as_deref()) {
            v.validate(&mut dxil).expect("a valid program");
        }
        dxil
    }

    #[test]
    fn the_layers_of_a_program_written_by_hand_are_read_by_gradients() {
        let names = |on| {
            let dxil = crate::emit::passes::with_layer_gradients(on, two_layers_ps);
            crate::emit::lower::int_image_load_tests::dxil_names(&dxil)
        };
        let has = |names: &[String], name: &str| names.iter().any(|n| n == name);
        let (on, off) = (names(true), names(false));
        assert!(
            has(&on, "dx.op.sampleGrad.f32") && !has(&on, "dx.op.sample.f32"),
            "{on:?}"
        );
        assert!(
            has(&off, "dx.op.sample.f32") && !has(&off, "dx.op.sampleGrad.f32"),
            "{off:?}"
        );
    }
}
