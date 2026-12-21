//! Layer reads that take their gradients where their coordinates are made
//! (`LEONIDA_JOINED_GRADIENTS`, programs listed in `by_hash::JOINED_GRADIENTS`).
//!
//! A layered material makes one or two coordinate pairs (a parallax-corrected
//! pair is a phi at the block where the parallax branches meet), then reads each
//! of its layers in a branch of its own, only where that layer has weight. The
//! console reads with implicit gradients and its texture unit takes them from
//! the four lanes of the quad, which all hold the coordinates: they were made
//! above the branches, with the whole quad running. On the host an implicit
//! read inside a branch is computed only by the lanes that entered it; where the
//! weights of the layers differ inside one quad (the sharp edges of a patch, the
//! dark seams of a road), a lane's neighbour is not in the branch, the gradient
//! is undefined, and the read can land on an unrelated level: a single pixel with
//! a steep normal, dark under a headlight.
//!
//! The rewrite takes the fine derivatives of the coordinate pairs at the end of
//! the join (every lane that made the coordinates is there) and turns each layer
//! read into a read by gradients, choosing them as the read chooses its pair.
//! The reads stay in their branches, with the same view, sampler, offsets and
//! level clamp; the sampler's own bias applies to a read by gradients as to an
//! implicit one. Nothing changes unless every two-channel implicit read at a
//! selected pair takes the same pairs from the same join.

use super::*;

/// `dx.op.sample` (60): opcode, view, sampler, four coordinates, three offsets, clamp.
const SAMPLE_ARGS: usize = 11;
/// `DerivFineX`, `DerivFineY`.
const FINE: [u32; 2] = [85, 86];
/// `dx.op.sampleGrad`.
const SAMPLE_GRAD: u32 = 63;

/// One layer read found by [`Module::joined_layer_gradients`].
struct Read {
    block: usize,
    id: u32,
    /// What chooses between the two pairs.
    cond: V,
    /// The join that makes both pairs: its phis.
    join: usize,
    /// `[u0, v0, u1, v1]`: the pair taken when `cond` holds, then the other.
    pairs: [V; 4],
}

impl Module {
    /// The layer reads of the program (see the module comment), or none when
    /// any of them is not of the expected shape.
    fn layer_reads(&self) -> Option<Vec<Read>> {
        let &sample = self.func_ids.get("dx.op.sample.f32")?;
        let reached = self.reached();
        let mut phi_block = HashMap::default();
        let mut channels = HashMap::<u32, u32>::default();
        for (b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &p in &blk.phis {
                phi_block.insert(V::Inst(p), b);
            }
            for &i in &blk.body {
                if let Op::Extract(V::Inst(r), c) = self.insts[i as usize].op {
                    *channels.entry(r).or_default() |= 1 << c;
                }
            }
        }
        let select = |v: V| match v {
            V::Inst(i) => match self.insts[i as usize].op {
                Op::Select(c, t, f) => Some((c, t, f)),
                _ => None,
            },
            _ => None,
        };
        let mut reads = Vec::new();
        for (b, blk) in self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]) {
            for &id in &blk.body {
                let Op::Call(f, args) = &self.insts[id as usize].op else {
                    continue;
                };
                // Normals: the first two channels only, of a 2D read.
                if *f != sample
                    || args.len() != SAMPLE_ARGS
                    || channels.get(&id) != Some(&3)
                    || !self.is_undef(args[5])
                    || !self.is_undef(args[6])
                {
                    continue;
                }
                let (Some((cu, u0, u1)), Some((cv, v0, v1))) = (select(args[3]), select(args[4])) else {
                    continue;
                };
                // A choice between values made in its own block is no layer read (the
                // program's other reads); one between joined values that is not exactly
                // a layer read leaves the whole program as it is.
                let pairs = [u0, v0, u1, v1];
                let Some(&join) = phi_block.get(&u0) else {
                    continue;
                };
                if cu != cv || pairs.iter().any(|p| phi_block.get(p) != Some(&join)) {
                    return None;
                }
                reads.push(Read { block: b, id, cond: cu, join, pairs });
            }
        }
        let first = reads.first()?;
        let tree = self.dominator_tree();
        let same = |r: &Read| {
            r.join == first.join && r.pairs == first.pairs && r.block != r.join && tree.dominates(r.join, r.block)
        };
        reads.iter().all(same).then_some(reads)
    }

    /// The rewrite of the module comment. Returns whether the program changed.
    pub(crate) fn joined_layer_gradients(&mut self) -> bool {
        let Some(reads) = self.layer_reads() else {
            return false;
        };
        let (join, pairs) = (reads[0].join, reads[0].pairs);
        let float = self.float();
        // [axis][u0, v0, u1, v1], at the end of the join, below its phis.
        let d = FINE.map(|code| pairs.map(|x| self.emit_dx_op(join, "unary.f32", Attr::ReadNone, float, code, &[x])));
        let undef = self.undef(float);
        for r in &reads {
            let start = self.blocks[r.block].body.len();
            let axis = |m: &mut Self, a: usize| {
                let u = m.select(r.block, r.cond, d[a][0], d[a][2]);
                let v = m.select(r.block, r.cond, d[a][1], d[a][3]);
                [u, v, undef]
            };
            let (dx, dy) = (axis(self, 0), axis(self, 1));
            let Op::Call(_, args) = &self.insts[r.id as usize].op else {
                unreachable!()
            };
            // The read's own arguments, the gradients before its clamp.
            let mut grad_args = args[1..SAMPLE_ARGS - 1].to_vec();
            grad_args.extend(dx);
            grad_args.extend(dy);
            grad_args.push(args[SAMPLE_ARGS - 1]);
            let ret = self.insts[r.id as usize].ty;
            let V::Inst(made) = self.emit_dx_op(r.block, "sampleGrad.f32", Attr::ReadOnly, ret, SAMPLE_GRAD, &grad_args)
            else {
                unreachable!()
            };
            // The new selects go right before the read, which takes the new call's
            // operation and keeps its number (its extracts stand).
            let body = &mut self.blocks[r.block].body;
            let mut added = body.split_off(start);
            added.pop();
            let at = body.iter().position(|&i| i == r.id).expect("the read is in its block");
            body.splice(at..at, added);
            self.insts[r.id as usize].op = self.insts[made as usize].op.clone();
        }
        // The implicit read may have no caller left: the validator refuses an unused declaration.
        self.drop_unused_functions();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::shader::Shader;

    /// A layered material by hand: a parallax branch whose two arms make two
    /// coordinate pairs, the join with their phis, then `layers` reads each in a
    /// branch of its own at the pair a uniform condition selects, and a last
    /// two-channel read at a choice between values of its own block (no layer
    /// read). `channels` are the channels each layer read is extracted at;
    /// `other_cond` makes the last layer choose `v` by another condition.
    struct Material {
        s: Shader,
        join: usize,
        reads: Vec<(usize, V)>,
        /// The read that is no layer read.
        plain: V,
    }

    fn material(layers: usize, channels: &[u32], other_cond: bool) -> Material {
        let mut s = Shader::new(true);
        let (f32t, entry) = (s.t.f32, s.entry);
        let (zero, undef_i, undef) = (s.m.i32(0), s.m.undef(s.t.i32), s.m.undef(f32t));
        let input = [0u8, 1, 2, 3].map(|c| {
            let col = s.m.i8(c);
            s.op(entry, "loadInput.f32", Attr::ReadNone, f32t, 4, &[zero, zero, col, undef_i])
        });
        let view = s.root_srv_handle(0);
        let sampler = s.sampler_handle(entry, 0);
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
        for n in 0..layers {
            let (arm, next) = (s.m.new_block(), s.m.new_block());
            let weight = s.m.bin(at, Bin::Mul, input[n % 4], half);
            let has = s.m.cmp(at, pred::OGT, weight, half);
            s.m.terminate(at, Term::CondBr(has, arm, next));
            let one = s.m.f32(1.0f32.to_bits());
            let first = s.m.cmp(arm, pred::OEQ, input[(n + 1) % 4], one);
            let other = if other_cond && n + 1 == layers {
                s.m.cmp(arm, pred::OEQ, input[(n + 2) % 4], one)
            } else {
                first
            };
            let u = s.m.select(arm, first, pairs[0], pairs[2]);
            let v = s.m.select(arm, other, pairs[1], pairs[3]);
            let read = s.op(arm, "sample.f32", Attr::ReadOnly, s.t.res_ret, 60, &[
                view, sampler, u, v, undef, undef, zero, zero, undef_i, undef,
            ]);
            let mut got = sum;
            for &c in channels {
                let x = s.m.extract(arm, read, c);
                got = s.m.bin(arm, Bin::Add, got, x);
            }
            s.m.terminate(arm, Term::Br(next));
            let phi = s.m.phi(next, f32t);
            s.m.set_phi(phi, vec![(sum, at), (got, arm)]);
            sum = phi;
            reads.push((arm, read));
            at = next;
        }
        let near = s.m.cmp(at, pred::OGT, sum, half);
        let pu = s.m.select(at, near, input[0], input[2]);
        let pv = s.m.select(at, near, input[1], input[3]);
        let plain = s.op(at, "sample.f32", Attr::ReadOnly, s.t.res_ret, 60, &[
            view, sampler, pu, pv, undef, undef, zero, zero, undef_i, undef,
        ]);
        for c in [0, 1] {
            let x = s.m.extract(at, plain, c);
            sum = s.m.bin(at, Bin::Add, sum, x);
        }
        let out_id = s.m.i32(0);
        let row = s.m.i32(0);
        let col = s.m.i8(0);
        s.op(at, "storeOutput.f32", Attr::NoUnwind, s.t.void, 5, &[out_id, row, col, sum]);
        s.m.terminate(at, Term::Ret);
        Material { s, join, reads, plain }
    }

    fn name_of(m: &Module, id: u32) -> String {
        match &m.insts[id as usize].op {
            Op::Call(f, _) => m.funcs[*f as usize].name.clone(),
            _ => String::new(),
        }
    }

    #[test]
    fn layer_reads_take_gradients_from_the_join() {
        let Material { mut s, join, reads, plain } = material(4, &[0, 1], false);
        assert!(s.m.joined_layer_gradients());
        // Four derivatives on each axis, at the end of the join.
        let derivs: Vec<u64> = s.m.blocks[join]
            .body
            .iter()
            .filter(|&&i| name_of(&s.m, i) == "dx.op.unary.f32")
            .filter_map(|&i| match &s.m.insts[i as usize].op {
                Op::Call(_, a) => s.m.int_k(a[0]).map(|k| k.1),
                _ => None,
            })
            .collect();
        assert_eq!(derivs, [85, 85, 85, 85, 86, 86, 86, 86]);
        for (block, read) in reads {
            let V::Inst(id) = read else { unreachable!() };
            // Still in its own branch, now a read by gradients.
            assert!(s.m.blocks[block].body.contains(&id));
            assert_eq!(name_of(&s.m, id), "dx.op.sampleGrad.f32");
            let Op::Call(_, args) = &s.m.insts[id as usize].op else { unreachable!() };
            assert_eq!(args.len(), 17);
            assert_eq!(s.m.int_k(args[0]), Some((32, 63)));
            // The gradients are made before the read, in its block.
            let pos = |v: V| {
                let V::Inst(i) = v else { return None };
                s.m.blocks[block].body.iter().position(|&x| x == i)
            };
            let at = pos(read).unwrap();
            for g in [args[10], args[11], args[13], args[14]] {
                assert!(pos(g).is_some_and(|p| p < at), "gradient made before the read");
                assert!(matches!(s.m.insts[match g { V::Inst(i) => i as usize, _ => unreachable!() }].op, Op::Select(..)));
            }
            assert!(s.m.is_undef(args[12]) && s.m.is_undef(args[15]));
        }
        // The read that is no layer read stays implicit.
        let V::Inst(plain) = plain else { unreachable!() };
        assert_eq!(name_of(&s.m, plain), "dx.op.sample.f32");
    }

    #[test]
    fn other_shapes_are_left_as_they_are() {
        // A read of three channels is no normal; a pair whose two halves are chosen by
        // different conditions is no pair: the whole program stays as it is.
        for (channels, other) in [(&[0u32, 1, 2][..], false), (&[0, 1][..], true)] {
            let Material { mut s, reads, .. } = material(4, channels, other);
            assert!(!s.m.joined_layer_gradients(), "{channels:?}, mixed conditions {other}");
            for (_, read) in reads {
                let V::Inst(id) = read else { unreachable!() };
                assert_eq!(name_of(&s.m, id), "dx.op.sample.f32");
            }
        }
    }
}
