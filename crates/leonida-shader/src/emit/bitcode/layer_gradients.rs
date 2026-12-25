//! `LEONIDA_LAYER_GRADIENTS`: the relief of a layered material is read with gradients made where
//! the pixels still are together.
//!
//! The title's roads blend two or four layers, wet or dry, each read behind a branch of its own at
//! one of two pairs of coordinates the pixel picks there. A read that names no level takes it from
//! the changes across the four pixels of a quad, and where a layer begins some of the four are not
//! behind its branch and never made the coordinates. The console takes what their registers hold,
//! far from the coordinates: the coarsest level, an even normal. D3D says nothing of it, and an
//! NVIDIA card (RTX 4070) then reads the finest level whatever the distance: normals that alias,
//! bright and dark points under headlights, others at each picture.
//!
//! Both pairs join in one block above the branches. Their changes are taken there, the pixel picks
//! among them as it does among the pairs, and the read names them (`sampleGrad`; the sampler's own
//! bias still counts). Where all four pixels take the layer at one pair they are the changes the
//! read took by itself, one for the quad (the coarse ones, as a read without gradients has one
//! level for it). Only reads of two components: the relief, whose errors the light makes large.
// Adapted: see docs/credits.md.

use super::opt::{Tree, dominates};
use super::uniform_analysis::{Level, Scope, UniformAnalysis};
use super::{Attr, Cast, Module, Op, Term, V, successors};
use crate::det::HashMap;

/// `dx.op.sampleGrad.f32`, `dx.op.unary.f32` of `DerivCoarseX` and `DerivCoarseY`.
const SAMPLE_GRAD: u32 = 63;
const COARSE: [u32; 2] = [83, 84];
/// Of a read's arguments, by place: its first coordinate, and the level clamp behind its offsets.
const COORDINATES: usize = 3;
const CLAMP: usize = 10;
/// The first two components, the only ones used of a map of normals.
const RELIEF: u32 = 0b11;

/// A read of a layer's relief: where it stands, what picks the pair, the pairs (u and v of one, u
/// and v of the other) and the block they join in.
struct Read {
    block: usize,
    inst: u32,
    picks: V,
    pairs: [[V; 2]; 2],
    join: usize,
}

impl Module {
    /// Gives the reads of layers' relief their gradients; how many.
    pub(crate) fn layer_gradients(&mut self) -> usize {
        let reads = self.layer_reads();
        let mut changes: HashMap<(usize, V), [V; 2]> = HashMap::default();
        for read in &reads {
            for v in read.pairs.into_iter().flatten() {
                changes
                    .entry((read.join, v))
                    .or_insert_with(|| self.changes_of(read.join, v));
            }
        }
        for read in &reads {
            let [near, far] = read
                .pairs
                .map(|pair| pair.map(|v| changes[&(read.join, v)]));
            self.read_with(read, near, far);
        }
        if !reads.is_empty() {
            // (a function declared and not called is refused, and these may have been its last calls)
            self.drop_unused_functions();
        }
        reads.len()
    }

    /// The bits of `v`, a float made of an integer's.
    fn before_bitcast(&self, v: V) -> V {
        match v {
            V::Inst(i) => match self.insts[i as usize].op {
                Op::Cast(Cast::Bitcast, bits) => bits,
                _ => v,
            },
            _ => v,
        }
    }

    fn layer_reads(&self) -> Vec<Read> {
        let sample = |i: u32| match &self.insts[i as usize].op {
            Op::Call(f, args) if self.funcs[*f as usize].name == "dx.op.sample.f32" => Some(args),
            _ => None,
        };
        let picked = |v: V| match self.before_bitcast(v) {
            V::Inst(i) => match self.insts[i as usize].op {
                Op::Select(c, a, b) => Some((c, self.before_bitcast(a), self.before_bitcast(b))),
                _ => None,
            },
            _ => None,
        };
        let mut found = Vec::new();
        for (block, b) in self.blocks.iter().enumerate() {
            for &inst in &b.body {
                let Some(args) = sample(inst) else { continue };
                if let (Some((picks, u, s)), Some((other, v, t))) =
                    (picked(args[COORDINATES]), picked(args[COORDINATES + 1]))
                    && picks == other
                {
                    found.push((block, inst, picks, [[u, v], [s, t]]));
                }
            }
        }
        if found.is_empty() {
            return Vec::new();
        }
        let mut joins: HashMap<V, usize> = HashMap::default();
        let mut used: HashMap<u32, u32> = HashMap::default();
        for (block, b) in self.blocks.iter().enumerate() {
            joins.extend(b.phis.iter().map(|&i| (V::Inst(i), block)));
            for &i in &b.body {
                if let Op::Extract(V::Inst(read), component) = self.insts[i as usize].op {
                    *used.entry(read).or_default() |= 1 << component;
                }
            }
        }
        let tree = self.dominator_tree();
        let levels = self.uniform_analysis(Scope::plain());
        let reads = found.into_iter().filter_map(|(block, inst, picks, pairs)| {
            let join = *joins.get(&pairs[0][0])?;
            let together = pairs.iter().flatten().all(|v| joins.get(v) == Some(&join));
            (together
                && used.get(&inst) == Some(&RELIEF)
                && join != block
                && dominates(&tree.idom, join, block)
                && self.some_pixels_only(&tree, &levels, block, join))
            .then_some(Read {
                block,
                inst,
                picks,
                pairs,
                join,
            })
        });
        reads.collect()
    }

    /// Whether some pixels of a quad may run `above`, which dominates `block`, and not `block`: a
    /// branch between the two that each pixel takes by itself, with a way past `block`.
    fn some_pixels_only(
        &self,
        tree: &Tree,
        levels: &UniformAnalysis,
        block: usize,
        above: usize,
    ) -> bool {
        let mut at = block;
        while at != above {
            at = tree.idom[at];
            if let Some(Term::CondBr(cond, x, y)) = self.blocks[at].term
                && x != y
                && levels.at(cond, at) == Level::Divergent
                && self.passes_by(at, block)
            {
                return true;
            }
        }
        false
    }

    /// Whether the program can end from `from` without running `block` again.
    pub(super) fn passes_by(&self, from: usize, block: usize) -> bool {
        let mut seen = vec![false; self.blocks.len()];
        let mut work = successors(self.blocks[from].term).to_vec();
        while let Some(b) = work.pop() {
            if b == block || std::mem::replace(&mut seen[b], true) {
                continue;
            }
            let next = successors(self.blocks[b].term);
            if next.is_empty() {
                return true;
            }
            work.extend(next.iter());
        }
        false
    }

    /// The changes of the coordinate `v` across and down the quad, at the end of block `at`.
    fn changes_of(&mut self, at: usize, v: V) -> [V; 2] {
        let float = self.float();
        let v = if self.type_of(v) == float {
            v
        } else {
            self.cast(at, Cast::Bitcast, v, float)
        };
        COARSE.map(|code| self.call_dx(at, "dx.op.unary.f32", Attr::ReadNone, float, code, vec![v]))
    }

    /// `read` with the changes of the pair its pixel picks: those of `near` where the pick holds,
    /// of `far` elsewhere (per coordinate, across and down).
    fn read_with(&mut self, read: &Read, near: [[V; 2]; 2], far: [[V; 2]; 2]) {
        let body = &self.blocks[read.block].body;
        let at = body
            .iter()
            .position(|&i| i == read.inst)
            .expect("the read is in its block");
        let rest = self.blocks[read.block].body.split_off(at);
        let mut gradients = Vec::with_capacity(6);
        for way in 0..2 {
            for (a, b) in near.iter().zip(&far) {
                gradients.push(self.select(read.block, read.picks, a[way], b[way]));
            }
            let float = self.float();
            gradients.push(self.undef(float));
        }
        let Op::Call(_, args) = &self.insts[read.inst as usize].op else {
            unreachable!("a read is a call")
        };
        let mut args = args[1..].to_vec();
        args.splice(CLAMP - 1..CLAMP - 1, gradients);
        let texel = self.insts[read.inst as usize].ty;
        let made = self.call_dx(
            read.block,
            "dx.op.sampleGrad.f32",
            Attr::ReadOnly,
            texel,
            SAMPLE_GRAD,
            args,
        );
        // The read keeps its place and its number, which the uses of its components name.
        let V::Inst(made) = made else {
            unreachable!("a call is an instruction")
        };
        self.blocks[read.block].body.pop();
        self.insts[read.inst as usize].op = self.insts[made as usize].op.clone();
        self.blocks[read.block].body.extend(rest);
    }

    /// Operation `code` of the DXIL function `name`, called in `block`.
    fn call_dx(
        &mut self,
        block: usize,
        name: &str,
        attr: Attr,
        ret: super::Ty,
        code: u32,
        args: Vec<V>,
    ) -> V {
        let mut params = vec![self.int(32)];
        params.extend(args.iter().map(|&a| self.type_of(a)));
        let ty = self.func_ty(ret, params);
        let f = self.function(name, ty, Some(attr), false);
        let mut all = vec![self.i32(code)];
        all.extend(args);
        self.call(block, f, all)
    }
}

#[cfg(test)]
mod tests {
    use super::super::pred;
    use super::*;

    /// What a made-up road differs in from the title's.
    #[derive(Clone, Copy)]
    struct Shape {
        layers: usize,
        /// The coordinates join as integers' bits.
        as_bits: bool,
        /// How many components of each read are used.
        components: u32,
        /// Each layer has a branch of its own, which every pixel takes by itself.
        own_branch: bool,
        /// The wave takes the layers' branches together.
        together: bool,
        /// The pairs join behind a branch each pixel takes by itself.
        join_apart: bool,
        /// The two coordinates pick their pair by different tests.
        two_picks: bool,
    }

    const ROAD: Shape = Shape {
        layers: 4,
        as_bits: false,
        components: 2,
        own_branch: true,
        together: false,
        join_apart: false,
        two_picks: false,
    };

    struct Road {
        m: Module,
        join: usize,
        layers: Vec<usize>,
    }

    fn road(shape: Shape) -> Road {
        let mut m = Module::default();
        let void = m.void();
        let main = m.func_ty(void, vec![]);
        m.ptr(main);
        m.function("main", main, None, true);
        let (float, int) = (m.float(), m.int(32));
        let blocks = |m: &mut Module| [(); 2].map(|()| m.new_block());
        let entry = m.new_block();
        let zero = m.i32(0);
        let (half, two) = (m.f32(0.5f32.to_bits()), m.f32(2.0f32.to_bits()));
        let first = m.i8(0);
        let undef = m.undef(int);
        let of_pixel = |m: &mut Module, row: u32| {
            let row = m.i32(row);
            m.call_dx(
                entry,
                "dx.op.loadInput.f32",
                Attr::ReadNone,
                float,
                4,
                vec![row, zero, first, undef],
            )
        };
        let (x, y) = (of_pixel(&mut m, 0), of_pixel(&mut m, 1));
        let own = m.cmp(entry, pred::OGT, x, half);
        let other = m.cmp(entry, pred::OGT, y, half);
        let ret = m.new_block();
        m.terminate(ret, Term::Ret);
        let from = if shape.join_apart {
            let inner = m.new_block();
            m.terminate(entry, Term::CondBr(own, inner, ret));
            inner
        } else {
            entry
        };
        // Two ways to the coordinates, and the block they join in.
        let [near, far] = blocks(&mut m);
        let join = m.new_block();
        m.terminate(from, Term::CondBr(other, near, far));
        let parts = [(near, x, y), (far, y, x)].map(|(block, a, b)| {
            m.terminate(block, Term::Br(join));
            [a, b].map(|v| {
                let v = m.bin(block, super::super::Bin::Mul, v, two);
                if shape.as_bits {
                    m.cast(block, Cast::Bitcast, v, int)
                } else {
                    v
                }
            })
        });
        let ty = if shape.as_bits { int } else { float };
        let [u, v, s, t] = [(0, 1), (1, 0), (1, 1), (0, 0)].map(|(a, b)| {
            let joined = m.phi(join, ty);
            m.set_phi(joined, vec![(parts[0][a], near), (parts[1][b], far)]);
            joined
        });
        let handle = m.named_struct("dx.types.Handle", vec![int]);
        let (index, sampler, alike) = (m.i32(0), m.bool(false), m.bool(false));
        let made = m.call_dx(
            entry,
            "dx.op.createHandleFromHeap",
            Attr::ReadNone,
            handle,
            218,
            vec![index, sampler, alike],
        );
        let bit = m.int(1);
        let wave = m.call_dx(
            entry,
            "dx.op.waveAnyTrue",
            Attr::NoUnwind,
            bit,
            113,
            vec![own],
        );
        let texel = m.named_struct("dx.types.ResRet.f32", vec![float, float, float, float, int]);
        let none = m.undef(float);
        let mut at = join;
        let mut layers = Vec::new();
        for k in 0..shape.layers {
            let (layer, next) = if shape.own_branch {
                let [layer, next] = blocks(&mut m);
                let test = if shape.together { wave } else { own };
                m.terminate(at, Term::CondBr(test, layer, next));
                (layer, Some(next))
            } else {
                (at, None)
            };
            let picks = [other, if shape.two_picks { own } else { other }];
            let [a, b] = [(picks[0], u, s), (picks[1], v, t)].map(|(pick, near, far)| {
                let picked = m.select(layer, pick, near, far);
                if shape.as_bits {
                    m.cast(layer, Cast::Bitcast, picked, float)
                } else {
                    picked
                }
            });
            let args = vec![made, made, a, b, none, none, zero, zero, undef, none];
            let read = m.call_dx(layer, "dx.op.sample.f32", Attr::ReadOnly, texel, 60, args);
            for component in 0..shape.components {
                let value = m.extract(layer, read, component);
                let (row, col) = (m.i32(k as u32), m.i8(component as u8));
                m.call_dx(
                    layer,
                    "dx.op.storeOutput.f32",
                    Attr::NoUnwind,
                    void,
                    5,
                    vec![row, zero, col, value],
                );
            }
            layers.push(layer);
            if let Some(next) = next {
                m.terminate(layer, Term::Br(next));
                at = next;
            }
        }
        m.terminate(at, Term::Br(ret));
        m.verify_after("the road");
        Road { m, join, layers }
    }

    impl Road {
        /// The arguments of the calls of `name` in `block`.
        fn calls(&self, block: usize, name: &str) -> Vec<&[V]> {
            let of = |&i: &u32| match &self.m.insts[i as usize].op {
                Op::Call(f, args) if self.m.funcs[*f as usize].name == name => Some(&args[..]),
                _ => None,
            };
            self.m.blocks[block].body.iter().filter_map(of).collect()
        }

        fn select(&self, v: V) -> [V; 3] {
            let V::Inst(i) = v else { panic!("{v:?}") };
            let Op::Select(c, a, b) = self.m.insts[i as usize].op else {
                panic!("{:?}", self.m.insts[i as usize].op)
            };
            [c, a, b]
        }
    }

    #[test]
    fn each_layer_reads_its_relief_with_the_changes_of_the_pair_it_reads_at() {
        for (as_bits, join_apart) in [(false, false), (true, false), (false, true)] {
            for layers in [2, 4] {
                let mut r = road(Shape {
                    layers,
                    as_bits,
                    join_apart,
                    ..ROAD
                });
                assert_eq!(r.m.layer_gradients(), layers);
                r.m.verify_after("layer_gradients");
                // Once for the four coordinates, across and down, where the pairs join.
                let ways = COARSE.map(|code| r.m.i32(code));
                assert_eq!(r.calls(r.join, "dx.op.unary.f32").len(), 8);
                for &layer in &r.layers {
                    assert!(
                        r.calls(layer, "dx.op.sample.f32").is_empty()
                            && r.calls(layer, "dx.op.unary.f32").is_empty()
                    );
                    let reads = r.calls(layer, "dx.op.sampleGrad.f32");
                    let [read] = reads[..] else {
                        panic!("{} reads", reads.len())
                    };
                    assert_eq!(read.len(), 17);
                    // Its gradients pick as its coordinates do, and are the changes of what those pick.
                    for (place, coordinate, way) in [
                        (10, 3, ways[0]),
                        (11, 4, ways[0]),
                        (13, 3, ways[1]),
                        (14, 4, ways[1]),
                    ] {
                        let [pick, near, far] = r.select(r.m.before_bitcast(read[coordinate]));
                        let [as_pick, d_near, d_far] = r.select(read[place]);
                        assert_eq!(pick, as_pick);
                        for (change, of) in [(d_near, near), (d_far, far)] {
                            let V::Inst(i) = change else {
                                panic!("{change:?}")
                            };
                            let Op::Call(_, args) = &r.m.insts[i as usize].op else {
                                panic!("no change")
                            };
                            assert_eq!((args[0], r.m.before_bitcast(args[1])), (way, of));
                        }
                    }
                }
                assert_eq!(r.m.layer_gradients(), 0, "a second time");
            }
        }
    }

    #[test]
    fn every_other_read_keeps_the_gradients_it_takes_itself() {
        let shapes = [
            (
                "a colour",
                Shape {
                    components: 3,
                    ..ROAD
                },
            ),
            (
                "a read every pixel makes",
                Shape {
                    own_branch: false,
                    ..ROAD
                },
            ),
            (
                "a branch the wave takes together",
                Shape {
                    together: true,
                    ..ROAD
                },
            ),
            (
                "two picks",
                Shape {
                    two_picks: true,
                    ..ROAD
                },
            ),
        ];
        for (what, shape) in shapes {
            let mut r = road(shape);
            let before = r.m.print_ir();
            assert_eq!(r.m.layer_gradients(), 0, "{what}");
            assert!(r.m.print_ir() == before, "{what}");
        }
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
