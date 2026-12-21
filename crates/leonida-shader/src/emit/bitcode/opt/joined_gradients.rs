//! Implicit-level reads in branches only part of a quad may take, read by gradients made where
//! the whole quad runs (`LEONIDA_JOINED_GRADIENTS`, every pixel program).
//!
//! A material reads some of its textures in a branch taken where a per-pixel value says so (a
//! layer's weight, a decal's mask). The console reads with implicit gradients and its texture
//! unit takes them from the four lanes of the quad, whatever the branch: the coordinates were
//! made, or their terms were, above the branch with the whole quad running. On the host an
//! implicit read inside such a branch is computed only by the lanes that entered it; where two
//! neighbours of a quad go different ways (the sharp edge of a patch, the dark seam between two
//! layers), the gradient is undefined and the read can land on an unrelated level: a single
//! pixel with a steep normal or a wrong colour, dark under a headlight.
//!
//! The rewrite finds every `sample` and `sampleBias` in a block that a branch on a pixel's own
//! value, not wave-uniform (`UniformAnalysis`), leaves to some lanes of a quad only. The nearest
//! block above it that no such branch leaves out is where every lane of the quad runs; there
//! the coordinates are made again from the same terms and their fine derivatives taken. Made
//! again: pure arithmetic; the phi of a two-way choice, as a `select` on the branch's
//! condition; and reads of memory the program does not write (a view without the UAV flag, or
//! any view of a program that stores to no buffer) at a given place (raw and typed buffers,
//! constants, `textureLoad`, `sampleLevel`), which give the same value there. Not: a loop's phi, a derivative, an implicit read. The read becomes a read by
//! gradients (`sampleGrad`) with those, in its own branch, with the same view, sampler,
//! offsets and clamp; a bias becomes the gradients scaled by `2^bias`. Where every lane of the
//! quad is in the branch the gradients are those of the same values, as before; where it is
//! not they are now defined. A read whose coordinates cannot be made again above the branch,
//! or whose view's shape is not known, is left as it is.
//!
//! The derivatives (`DerivCoarse`/`DerivFine`) and quad reads (`quadReadLaneAt` at a fixed
//! lane, `quadOp`) of those blocks, such as the ones a material's own level choice is made of,
//! move to that block above too, on their operand made again there, when it can be.

use super::pressure::post_dominators;
use super::*;

/// `dx.op.sample`.
const SAMPLE: u64 = 60;
/// `dx.op.sampleBias`.
const SAMPLE_BIAS: u64 = 61;
/// `dx.op.sampleGrad`.
const SAMPLE_GRAD: u32 = 63;
/// `DerivFineX`, `DerivFineY`.
const FINE: [u32; 2] = [85, 86];
/// `dx.op.unary` `Exp` (base 2).
const EXP2: u32 = 21;
/// The most instructions made again for the coordinates of one read.
const MOST_MADE: usize = 192;
/// Reads of memory the program does not write (a view without the UAV flag, or any view when
/// the program stores to no buffer) that are made again above a branch too: the same place
/// gives the same value there.
const READS: [&str; 5] =
    ["dx.op.rawBufferLoad.", "dx.op.bufferLoad.", "dx.op.textureLoad.", "dx.op.sampleLevel.", "dx.op.cbufferLoadLegacy."];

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

/// Calls whose value depends only on their arguments and that may run in any lane: made again
/// above a branch for the derivatives of a coordinate. Derivatives and every memory read but
/// constant buffers are not.
fn speculable_call(name: &str, code: Option<u64>) -> bool {
    const PURE: [&str; 13] = [
        "dx.op.unary.",
        "dx.op.unaryBits.",
        "dx.op.binary.",
        "dx.op.tertiary.",
        "dx.op.quaternary.",
        "dx.op.dot2.",
        "dx.op.dot3.",
        "dx.op.dot4.",
        "dx.op.cbufferLoadLegacy.",
        "dx.op.loadInput.",
        "dx.op.legacyF16ToF32",
        "dx.op.legacyF32ToF16",
        "dx.op.annotateHandle",
    ];
    let derivative = name.starts_with("dx.op.unary.") && matches!(code, Some(83..=86));
    !derivative && (PURE.iter().any(|p| name.starts_with(p)) || name.starts_with("dx.op.createHandle"))
}

/// One implicit-level read in a split block.
struct Read {
    block: usize,
    id: u32,
    /// [`SAMPLE`] or [`SAMPLE_BIAS`].
    code: u64,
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
    ["dx.op.waveReadLaneFirst.", "dx.op.waveActive", "dx.op.waveAnyTrue.", "dx.op.waveAllTrue.", "dx.op.waveAllEqual."]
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
                } else if name.starts_with("dx.op.quadReadLaneAt.") || name.starts_with("dx.op.waveReadLaneAt.") {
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
        let Op::Call(f, args) = &self.insts[i as usize].op else { return None };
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
        let Op::Bin(op, a, b, _) = self.insts[i as usize].op else { return false };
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
                    Op::Bin(o, a, b, _) if o == op && leaves.len() + stack.len() < 8 => stack.extend([a, b]),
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
        let outer = across(a, b).map(|d| (a, d)).or(across(b, a).map(|d| (b, d)));
        let Some((V::Inst(y), d)) = outer else { return false };
        let Op::Bin(o, p, q, _) = self.insts[y as usize].op else { return false };
        let inner = across(p, q).or(across(q, p));
        o == op && inner.is_some_and(|e| e != d)
    }

    /// Per block: whether a branch on a value that can differ between the pixels of a quad
    /// ([`Self::per_pixel_value`]) and between lanes (`UniformAnalysis`: not wave-uniform)
    /// leaves it to some of them only (the blocks between such a branch and the block that
    /// post-dominates it). A phi where such a branch joins, and a value made between it and
    /// its join that is read past the join (a loop's count at a per-pixel exit), differ too.
    fn split_quad_blocks(&self, reached: &[bool]) -> Vec<bool> {
        let (n, ni) = (self.blocks.len(), self.insts.len());
        let mut split = vec![false; n];
        let ua = self.uniform_analysis(Scope::plain());
        let tree = self.dominator_tree();
        let ipdom = post_dominators(self, &tree);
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
        split
    }

    /// The DXIL resource kind of view handle `view`, when it is an annotated handle.
    fn view_kind(&self, view: V) -> Option<u64> {
        let V::Inst(h) = view else { return None };
        let Op::Call(f, args) = &self.insts[h as usize].op else { return None };
        if self.funcs[*f as usize].name != "dx.op.annotateHandle" {
            return None;
        }
        let V::Const(p) = *args.get(2)? else { return None };
        let Const::Aggregate(fields) = &self.consts[p as usize].1 else { return None };
        match self.consts[*fields.first()? as usize].1 {
            Const::Int(k) => Some(k as u64 & 0xff),
            _ => None,
        }
    }

    /// Whether `view` is an annotated handle of a view the program cannot write (no UAV flag,
    /// bit 12 of the first property word).
    fn read_only_view(&self, view: V) -> bool {
        let V::Inst(h) = view else { return false };
        let Op::Call(f, args) = &self.insts[h as usize].op else { return false };
        if self.funcs[*f as usize].name != "dx.op.annotateHandle" {
            return false;
        }
        let Some(&V::Const(p)) = args.get(2) else { return false };
        let Const::Aggregate(fields) = &self.consts[p as usize].1 else { return false };
        fields.first().is_some_and(|&k| matches!(self.consts[k as usize].1, Const::Int(w) if w & 0x1000 == 0))
    }

    /// The implicit-level reads of the split blocks.
    fn split_reads(&self, reached: &[bool], split: &[bool]) -> Vec<Read> {
        let mut reads = Vec::new();
        for b in (0..self.blocks.len()).filter(|&b| reached[b] && split[b]) {
            for &id in &self.blocks[b].body {
                let Op::Call(f, args) = &self.insts[id as usize].op else {
                    continue;
                };
                let name = self.funcs[*f as usize].name.as_str();
                let code = match (name.strip_prefix("dx.op.sample."), name.strip_prefix("dx.op.sampleBias.")) {
                    (Some(_), _) => SAMPLE,
                    (_, Some(_)) => SAMPLE_BIAS,
                    _ => continue,
                };
                let len = if code == SAMPLE { 11 } else { 12 };
                if args.len() == len && args.first().and_then(|&a| self.int_k(a)).map(|k| k.1) == Some(code) {
                    reads.push(Read { block: b, id, code });
                }
            }
        }
        reads
    }

    /// The derivatives (`DerivCoarse`/`DerivFine`) and quad reads (`quadReadLaneAt` at a fixed
    /// lane, `quadOp`) of the split blocks, in the order of the dominator tree: each takes its
    /// value from lanes a split quad has not run.
    fn split_quad_ops(&self, tree: &Tree, split: &[bool]) -> Vec<(usize, u32)> {
        let mut ops = Vec::new();
        for &b in tree.order.iter().filter(|&&b| split[b]) {
            for &id in &self.blocks[b].body {
                let Op::Call(f, args) = &self.insts[id as usize].op else { continue };
                let name = self.funcs[*f as usize].name.as_str();
                let code = args.first().and_then(|&a| self.int_k(a)).map(|k| k.1);
                let fixed = |n: usize| args.get(n).is_some_and(|&a| self.int_k(a).is_some());
                let quad = match code {
                    Some(83..=86) => name.starts_with("dx.op.unary."),
                    Some(122) => name.starts_with("dx.op.quadReadLaneAt.") && fixed(2),
                    Some(123) => name.starts_with("dx.op.quadOp.") && fixed(2),
                    _ => false,
                };
                if quad && args.len() >= 2 {
                    ops.push((b, id));
                }
            }
        }
        ops
    }

    /// `v` available at the end of block `at`: itself when it is made in a block that dominates
    /// `at`, otherwise made again there from such values, through pure instructions only
    /// ([`speculable_call`]; no phi, no memory). `None` when it cannot be.
    #[allow(clippy::too_many_arguments)]
    fn made_at(
        &mut self,
        at: usize,
        v: V,
        home: &[usize],
        tree: &Tree,
        made: &mut HashMap<(usize, V), V>,
        budget: &mut usize,
        loads: bool,
    ) -> Option<V> {
        let V::Inst(i) = v else { return Some(v) };
        let h = *home.get(i as usize)?;
        if h == usize::MAX {
            return None;
        }
        if h == at || tree.dominates(h, at) {
            return Some(v);
        }
        if let Some(&m) = made.get(&(at, v)) {
            return Some(m);
        }
        *budget = budget.checked_sub(1)?;
        let Inst { ty, op } = self.insts[i as usize].clone();
        if let Op::Phi(incoming) = &op {
            return self.made_choice(at, i, h, incoming, home, tree, made, budget, loads);
        }
        let pure = match &op {
            Op::Bin(b, a, _, _) => {
                let float = matches!(self.types[self.type_of(*a).0 as usize], TypeDef::Float | TypeDef::Half | TypeDef::Double);
                // (an integer division or remainder may trap in a lane that did not take the branch)
                float || !matches!(b, Bin::UDiv | Bin::SDiv | Bin::URem)
            }
            Op::Cast(..) | Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => true,
            Op::Call(f, args) => {
                let name = &self.funcs[*f as usize].name;
                speculable_call(name, args.first().and_then(|&a| self.int_k(a)).map(|k| k.1))
                    || (READS.iter().any(|r| name.starts_with(r))
                        && (loads || args.get(1).is_some_and(|&h| self.read_only_view(h))))
            }
            Op::Phi(_) | Op::Gep(..) | Op::Load(_) | Op::Store(..) | Op::AtomicRmw(..) | Op::CmpXchg(..) => false,
        };
        if !pure {
            return None;
        }
        let mut operands = Vec::new();
        for_each_operand(&op, |o| operands.push(o));
        let mut again = Vec::with_capacity(operands.len());
        for o in operands {
            again.push(self.made_at(at, o, home, tree, made, budget, loads)?);
        }
        let mut op = op;
        let mut next = again.into_iter();
        map_operands(&mut op, |o| next.next().unwrap_or(o));
        let m = self.push(at, ty, op);
        made.insert((at, v), m);
        Some(m)
    }

    /// A phi `i` of block `join` made again at `at` as the choice it is: `join`'s immediate
    /// dominator ends in a branch on `c`, and each of the two incoming values comes from one
    /// way of it (the way's block dominates the edge, or the edge is the way itself); then
    /// `select(c, from the true way, from the false way)`, each made again at `at`. Any other
    /// phi (a loop's, one of more ways) cannot be.
    #[allow(clippy::too_many_arguments)]
    fn made_choice(
        &mut self,
        at: usize,
        i: u32,
        join: usize,
        incoming: &[(V, usize)],
        home: &[usize],
        tree: &Tree,
        made: &mut HashMap<(usize, V), V>,
        budget: &mut usize,
        loads: bool,
    ) -> Option<V> {
        let d = *tree.idom.get(join)?;
        let Some(Term::CondBr(c, t, f)) = self.blocks.get(d)?.term else { return None };
        if d == join || t == f {
            return None;
        }
        let way = |p: usize| {
            if p == d {
                (t == join).then_some(true).or((f == join).then_some(false))
            } else if t != join && tree.dominates(t, p) {
                Some(true)
            } else if f != join && tree.dominates(f, p) {
                Some(false)
            } else {
                None
            }
        };
        let [(a, pa), (b, pb)] = incoming else { return None };
        let (wa, wb) = (way(*pa)?, way(*pb)?);
        if wa == wb {
            return None;
        }
        let (yes, no) = if wa { (*a, *b) } else { (*b, *a) };
        let c = self.made_at(at, c, home, tree, made, budget, loads)?;
        let yes = self.made_at(at, yes, home, tree, made, budget, loads)?;
        let no = self.made_at(at, no, home, tree, made, budget, loads)?;
        let m = self.select(at, c, yes, no);
        made.insert((at, V::Inst(i)), m);
        Some(m)
    }

    /// The rewrite of the module comment. Returns whether the program changed.
    pub(crate) fn joined_layer_gradients(&mut self) -> bool {
        let reached = self.reached();
        let split = self.split_quad_blocks(&reached);
        let reads = self.split_reads(&reached, &split);
        let tree = self.dominator_tree();
        let quad_ops = self.split_quad_ops(&tree, &split);
        if reads.is_empty() && quad_ops.is_empty() {
            return false;
        }
        let mut home = vec![usize::MAX; self.insts.len()];
        for (b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &i in blk.phis.iter().chain(&blk.body) {
                home[i as usize] = b;
            }
        }
        // (memory the program never writes reads the same above a branch)
        let loads = !self.has_any_buffer_stores();
        let float = self.float();
        let undef = self.undef(float);
        let mut made = HashMap::default();
        let mut derivatives = HashMap::<(usize, V), [V; 2]>::default();
        let mut changed = false;
        let whole_above = |b: usize| {
            let mut at = b;
            while split[at] && at != 0 {
                at = tree.idom[at];
            }
            (!split[at]).then_some(at)
        };
        // Derivatives and quad reads in split blocks run where the quad is whole, on their
        // operand made again there (in the order of the dominator tree: one moved is there for
        // the next).
        for (block, id) in quad_ops {
            let Some(at) = whole_above(block) else { continue };
            let Op::Call(_, args) = &self.insts[id as usize].op else { unreachable!() };
            let operand = args[1];
            let mut budget = MOST_MADE;
            let Some(v) = self.made_at(at, operand, &home, &tree, &mut made, &mut budget, loads) else {
                continue;
            };
            self.blocks[block].body.retain(|&i| i != id);
            if let Op::Call(_, args) = &mut self.insts[id as usize].op {
                args[1] = v;
            }
            self.blocks[at].body.push(id);
            home[id as usize] = at;
            changed = true;
        }
        for r in &reads {
            // The nearest block above the read that every lane of its quads runs.
            let Some(at) = whole_above(r.block) else { continue };
            let Op::Call(_, args) = &self.insts[r.id as usize].op else {
                unreachable!()
            };
            let args = args.clone();
            let Some(width) = self.view_kind(args[1]).and_then(gradient_width) else {
                continue;
            };
            // [axis][component]
            let mut grads = [[undef; 3]; 2];
            let mut budget = MOST_MADE;
            let mut whole = true;
            for k in 0..width {
                let Some(c) = self.made_at(at, args[3 + k], &home, &tree, &mut made, &mut budget, loads) else {
                    whole = false;
                    break;
                };
                let d = match derivatives.get(&(at, c)) {
                    Some(&d) => d,
                    None => {
                        let d = FINE.map(|code| self.emit_dx_op(at, "unary.f32", Attr::ReadNone, float, code, &[c]));
                        derivatives.insert((at, c), d);
                        d
                    }
                };
                grads[0][k] = d[0];
                grads[1][k] = d[1];
            }
            if !whole {
                continue;
            }
            // What is made for the read goes right before it, in its block.
            let start = self.blocks[r.block].body.len();
            if r.code == SAMPLE_BIAS {
                let scale = self.emit_dx_op(r.block, "unary.f32", Attr::ReadNone, float, EXP2, &[args[10]]);
                for g in grads.iter_mut().flat_map(|a| a[..width].iter_mut()) {
                    *g = self.bin(r.block, Bin::Mul, *g, scale);
                }
            }
            let clamp = args[args.len() - 1];
            let mut grad_args = args[1..10].to_vec();
            grad_args.extend(grads[0]);
            grad_args.extend(grads[1]);
            grad_args.push(clamp);
            let ret = self.insts[r.id as usize].ty;
            let Op::Call(f, _) = &self.insts[r.id as usize].op else {
                unreachable!()
            };
            let name = &self.funcs[*f as usize].name;
            let suffix = format!("sampleGrad.{}", name.rsplit('.').next().unwrap_or("f32"));
            let V::Inst(new) = self.emit_dx_op(r.block, &suffix, Attr::ReadOnly, ret, SAMPLE_GRAD, &grad_args) else {
                unreachable!()
            };
            // The read takes the new call's operation and keeps its number (its extracts stand).
            let body = &mut self.blocks[r.block].body;
            let mut added = body.split_off(start);
            added.pop();
            let pos = body.iter().position(|&i| i == r.id).expect("the read is in its block");
            body.splice(pos..pos, added);
            self.insts[r.id as usize].op = self.insts[new as usize].op.clone();
            changed = true;
        }
        if changed {
            // An implicit read may have no caller left: the validator refuses an unused declaration.
            self.drop_unused_functions();
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::shader::Shader;

    fn name_of(m: &Module, id: u32) -> String {
        match &m.insts[id as usize].op {
            Op::Call(f, _) => m.funcs[*f as usize].name.clone(),
            _ => String::new(),
        }
    }

    fn id(v: V) -> u32 {
        let V::Inst(i) = v else { unreachable!() };
        i
    }

    /// The block `v` is made in.
    fn block_of(m: &Module, v: V) -> Option<usize> {
        let V::Inst(i) = v else { return None };
        m.blocks.iter().position(|b| b.phis.contains(&i) || b.body.contains(&i))
    }

    /// A 2D (`kind` 2) or 2D array (7) view and a sampler, made in the entry.
    fn view(s: &mut Shader, kind: u32) -> (V, V) {
        let (entry, zero) = (s.entry, s.m.i32(0));
        let view = s.heap_handle(entry, zero, false, false, (kind, 1033));
        (view, s.sampler_handle(entry, 0))
    }

    fn inputs(s: &mut Shader) -> [V; 4] {
        let (f32t, entry) = (s.t.f32, s.entry);
        let (zero, undef_i) = (s.m.i32(0), s.m.undef(s.t.i32));
        [0u8, 1, 2, 3].map(|c| {
            let col = s.m.i8(c);
            s.op(entry, "loadInput.f32", Attr::ReadNone, f32t, 4, &[zero, zero, col, undef_i])
        })
    }

    /// A layered material by hand: a parallax branch whose two arms make two coordinate
    /// pairs, the join with their phis, then four layers each read in a branch of its own
    /// taken where the layer's per-pixel weight says, a two-channel read and a three-channel
    /// one at the pair a condition selects, the second at a coordinate made in the branch.
    #[test]
    fn layer_reads_take_gradients_where_the_quad_is_whole() {
        let mut s = Shader::new(true);
        let (f32t, entry) = (s.t.f32, s.entry);
        let input = inputs(&mut s);
        let (view, sampler) = view(&mut s, 2);
        let (zero, undef_i, undef) = (s.m.i32(0), s.m.undef(s.t.i32), s.m.undef(f32t));
        let half = s.m.f32(0.5f32.to_bits());
        let steep = s.m.cmp(entry, pred::OGT, input[2], half);
        let (left, right, join) = (s.m.new_block(), s.m.new_block(), s.m.new_block());
        s.m.terminate(entry, Term::CondBr(steep, left, right));
        let arms = [left, right].map(|b| {
            let k = s.m.f32(if b == left { 0.25f32 } else { 0.75f32 }.to_bits());
            let made = [0, 1, 2, 3].map(|n| {
                let scaled = s.m.bin(b, Bin::Mul, input[3], k);
                s.m.bin(b, Bin::Add, input[n % 2], scaled)
            });
            s.m.terminate(b, Term::Br(join));
            made
        });
        let pairs = [0, 1, 2, 3].map(|n| {
            let phi = s.m.phi(join, f32t);
            s.m.set_phi(phi, vec![(arms[0][n], left), (arms[1][n], right)]);
            phi
        });
        let mut at = join;
        let mut sum = s.m.f32(0);
        let mut reads = Vec::new();
        for n in 0..4 {
            let (arm, next) = (s.m.new_block(), s.m.new_block());
            let weight = s.m.bin(at, Bin::Mul, input[n % 4], half);
            let has = s.m.cmp(at, pred::OGT, weight, half);
            s.m.terminate(at, Term::CondBr(has, arm, next));
            let one = s.m.f32(1.0f32.to_bits());
            let first = s.m.cmp(arm, pred::OEQ, input[(n + 1) % 4], one);
            let u = s.m.select(arm, first, pairs[0], pairs[2]);
            let v = s.m.select(arm, first, pairs[1], pairs[3]);
            let scale = s.m.f32(2.0f32.to_bits());
            let u2 = s.m.bin(arm, Bin::Mul, u, scale);
            let mut got = sum;
            for (x, channels) in [(u, &[0u32, 1][..]), (u2, &[0, 1, 2][..])] {
                let read = s.op(arm, "sample.f32", Attr::ReadOnly, s.t.res_ret, 60, &[
                    view, sampler, x, v, undef, undef, zero, zero, undef_i, undef,
                ]);
                for &c in channels {
                    let e = s.m.extract(arm, read, c);
                    got = s.m.bin(arm, Bin::Add, got, e);
                }
                reads.push((arm, at, read));
            }
            s.m.terminate(arm, Term::Br(next));
            let phi = s.m.phi(next, f32t);
            s.m.set_phi(phi, vec![(sum, at), (got, arm)]);
            sum = phi;
            at = next;
        }
        let out = [s.m.i32(0), s.m.i32(0), s.m.i8(0)];
        s.op(at, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &[out[0], out[1], out[2], sum]);
        s.m.terminate(at, Term::Ret);

        assert!(s.m.joined_layer_gradients());
        for (arm, above, read) in reads {
            let read_id = id(read);
            // Still in its own branch, now a read by gradients, its coordinates as they were.
            assert!(s.m.blocks[arm].body.contains(&read_id));
            assert_eq!(name_of(&s.m, read_id), "dx.op.sampleGrad.f32");
            let Op::Call(_, args) = s.m.insts[read_id as usize].op.clone() else { unreachable!() };
            assert_eq!(args.len(), 17);
            assert_eq!(s.m.int_k(args[0]), Some((32, 63)));
            // Two components on each axis, each a fine derivative made in the block that
            // branches to the layer, where the whole quad runs; the third left undefined.
            for (g, code) in [(args[10], 85), (args[11], 85), (args[13], 86), (args[14], 86)] {
                assert_eq!(name_of(&s.m, id(g)), "dx.op.unary.f32");
                let Op::Call(_, d) = &s.m.insts[id(g) as usize].op else { unreachable!() };
                assert_eq!(s.m.int_k(d[0]).map(|k| k.1), Some(code));
                assert_eq!(block_of(&s.m, g), Some(above));
                // Of a value made in that block, not of the one in the branch.
                assert_eq!(block_of(&s.m, d[1]).map(|b| b == above || b == join || b == entry), Some(true));
            }
            assert!(s.m.is_undef(args[12]) && s.m.is_undef(args[15]));
        }
    }

    /// A read in a branch on a value the quad shares, a read at a loop's phi and one through a
    /// view whose shape is not known stay implicit; a read at the phi of an inner choice takes
    /// the gradients of that choice made above; a biased read in a per-pixel branch takes its
    /// gradients scaled by `2^bias`; a derivative in the branch moves above it.
    #[test]
    fn only_reads_a_quad_may_split_on_are_rewritten() {
        let mut s = Shader::new(true);
        let (f32t, entry) = (s.t.f32, s.entry);
        let input = inputs(&mut s);
        let (view, sampler) = view(&mut s, 2);
        let (zero, undef_i, undef) = (s.m.i32(0), s.m.undef(s.t.i32), s.m.undef(f32t));
        let unknown = s.m.undef(s.t.handle);
        let half = s.m.f32(0.5f32.to_bits());
        let sample = |s: &mut Shader, b: usize, view: V, u: V, v: V| {
            s.op(b, "sample.f32", Attr::ReadOnly, s.t.res_ret, 60, &[
                view, sampler, u, v, undef, undef, zero, zero, undef_i, undef,
            ])
        };
        // A branch on the sum of an input over the quad (its four lanes read at fixed lanes):
        // the same in the four pixels.
        let (uni, after) = (s.m.new_block(), s.m.new_block());
        let mut quad = s.m.f32(0);
        for lane in 0..4 {
            let k = s.m.i32(lane);
            let x = s.op(entry, "quadReadLaneAt.f32", Attr::NoUnwind, f32t, 122, &[input[3], k]);
            quad = s.m.bin(entry, Bin::Add, quad, x);
        }
        let any = s.m.cmp(entry, pred::OGT, quad, half);
        s.m.terminate(entry, Term::CondBr(any, uni, after));
        let kept_uniform = sample(&mut s, uni, view, input[0], input[1]);
        s.m.terminate(uni, Term::Br(after));
        // A per-pixel branch: an inner diamond makes a phi, then three reads.
        let (arm, a, b, inner, lp, tail) =
            (s.m.new_block(), s.m.new_block(), s.m.new_block(), s.m.new_block(), s.m.new_block(), s.m.new_block());
        let has = s.m.cmp(after, pred::OGT, input[2], half);
        s.m.terminate(after, Term::CondBr(has, arm, tail));
        let more = s.m.cmp(arm, pred::OGT, input[3], half);
        let two = s.m.f32(2.0f32.to_bits());
        let scaled = s.m.bin(arm, Bin::Mul, input[0], two);
        s.m.terminate(arm, Term::CondBr(more, a, b));
        s.m.terminate(a, Term::Br(inner));
        s.m.terminate(b, Term::Br(inner));
        let phi = s.m.phi(inner, f32t);
        s.m.set_phi(phi, vec![(input[0], a), (input[1], b)]);
        let chosen = sample(&mut s, inner, view, phi, input[1]);
        let derivative = s.op(inner, "unary.f32", Attr::ReadNone, f32t, 85, &[scaled]);
        let kept_unknown = sample(&mut s, inner, unknown, input[0], input[1]);
        let bias = s.m.f32(1.5f32.to_bits());
        let biased = s.op(inner, "sampleBias.f32", Attr::ReadOnly, s.t.res_ret, 61, &[
            view, sampler, input[0], input[1], undef, undef, zero, zero, undef_i, bias, undef,
        ]);
        let mut sum = s.m.f32(0);
        sum = s.m.bin(inner, Bin::Add, sum, derivative);
        for r in [kept_uniform, chosen, kept_unknown, biased] {
            let block = block_of(&s.m, r).unwrap();
            let e = s.m.extract(block, r, 0);
            if block == inner {
                sum = s.m.bin(inner, Bin::Add, sum, e);
            }
        }
        // A loop: its phi is no choice of one branch.
        s.m.terminate(inner, Term::Br(lp));
        let k = s.m.phi(lp, f32t);
        let next = s.m.bin(lp, Bin::Mul, k, half);
        s.m.set_phi(k, vec![(input[0], inner), (next, lp)]);
        let kept_loop = sample(&mut s, lp, view, k, input[1]);
        let e = s.m.extract(lp, kept_loop, 0);
        let looped = s.m.bin(lp, Bin::Add, sum, e);
        let again = s.m.cmp(lp, pred::OGT, next, input[3]);
        s.m.terminate(lp, Term::CondBr(again, lp, tail));
        let total = s.m.phi(tail, f32t);
        let nothing = s.m.f32(0);
        s.m.set_phi(total, vec![(nothing, after), (looped, lp)]);
        let out = [s.m.i32(0), s.m.i32(0), s.m.i8(0)];
        s.op(tail, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &[out[0], out[1], out[2], total]);
        s.m.terminate(tail, Term::Ret);

        assert!(s.m.joined_layer_gradients());
        for kept in [kept_uniform, kept_loop, kept_unknown] {
            assert_eq!(name_of(&s.m, id(kept)), "dx.op.sample.f32");
        }
        // The choice made above: the derivatives of a select made in `after`.
        assert_eq!(name_of(&s.m, id(chosen)), "dx.op.sampleGrad.f32");
        let Op::Call(_, c) = s.m.insts[id(chosen) as usize].op.clone() else { unreachable!() };
        let Op::Call(_, d) = s.m.insts[id(c[10]) as usize].op.clone() else { unreachable!() };
        assert!(matches!(s.m.insts[id(d[1]) as usize].op, Op::Select(..)));
        assert_eq!(block_of(&s.m, d[1]), Some(after));
        // The derivative now runs in `after`, of the product made again there.
        assert_eq!(block_of(&s.m, derivative), Some(after));
        let Op::Call(_, d) = s.m.insts[id(derivative) as usize].op.clone() else { unreachable!() };
        assert_ne!(d[1], scaled);
        assert_eq!(block_of(&s.m, d[1]), Some(after));
        assert_eq!(name_of(&s.m, id(biased)), "dx.op.sampleGrad.f32");
        let Op::Call(_, args) = s.m.insts[id(biased) as usize].op.clone() else { unreachable!() };
        // Each gradient the derivative made in `after` (the inputs' own) times 2^bias, in the read's block.
        for g in [args[10], args[11], args[13], args[14]] {
            let Op::Bin(Bin::Mul, d, scale, _) = s.m.insts[id(g) as usize].op else { panic!("scaled") };
            assert_eq!(block_of(&s.m, g), Some(inner));
            assert_eq!(block_of(&s.m, d), Some(after));
            let Op::Call(_, e) = &s.m.insts[id(scale) as usize].op else { panic!("exp2") };
            assert_eq!((s.m.int_k(e[0]).map(|k| k.1), e[1]), (Some(21), bias));
        }
        // The clamp is the read's own.
        assert!(s.m.is_undef(args[16]));
    }

    /// No read in a split block: nothing changes.
    #[test]
    fn a_program_without_split_reads_is_left_as_it_is() {
        let mut s = Shader::new(true);
        let input = inputs(&mut s);
        let (view, sampler) = view(&mut s, 7);
        let entry = s.entry;
        let (zero, undef_i, undef) = (s.m.i32(0), s.m.undef(s.t.i32), s.m.undef(s.t.f32));
        let read = s.op(entry, "sample.f32", Attr::ReadOnly, s.t.res_ret, 60, &[
            view, sampler, input[0], input[1], input[2], undef, zero, zero, undef_i, undef,
        ]);
        let e = s.m.extract(entry, read, 0);
        let out = [s.m.i32(0), s.m.i32(0), s.m.i8(0)];
        s.op(entry, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &[out[0], out[1], out[2], e]);
        s.m.terminate(entry, Term::Ret);
        assert!(!s.m.joined_layer_gradients());
        assert_eq!(name_of(&s.m, id(read)), "dx.op.sample.f32");
    }

    /// A value combined over its quad, by reads at the four lanes or by exchanges, is the
    /// quad's own; three lanes, or two values, are not.
    #[test]
    fn quad_reductions_are_the_quads() {
        let mut s = Shader::new(true);
        let (i32t, entry) = (s.t.i32, s.entry);
        let input = inputs(&mut s);
        let x = s.m.cast(entry, Cast::FpToUi, input[0], i32t);
        let other = s.m.cast(entry, Cast::FpToUi, input[1], i32t);
        let lane = |s: &mut Shader, v: V, k: u32| {
            let k = s.m.i32(k);
            s.op(entry, "quadReadLaneAt.i32", Attr::NoUnwind, i32t, 122, &[v, k])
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
        assert_eq!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(gradient_width), [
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
        ]);
    }
}
