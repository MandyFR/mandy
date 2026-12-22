//! Work whose only use is one side of a select, put behind a branch the wave takes together.
//!
//! The console's compiler computes both sides of a choice and keeps one (`v_cndmask_b32`), the
//! light and shadow terms of a lamp that does not reach the lane among them. Here the selects of a
//! block that share a condition, and what computes the side they take under it and nothing else, go
//! into a block of their own (the arm), run
//! - where the condition is alike in the whole wave: when it holds;
//! - else when it holds in some lane of the wave (`waveAnyTrue`), with the selects still there, so
//!   a lane where it does not hold gets the other side as before.
//!
//! Only compute programs, and only what a lane may leave out or compute later with the same result:
//! arithmetic, constants, and reads of buffers and textures with a level of detail of their own. The
//! scan upwards stops at the first other operation (stores, atomics, barriers, wave and quad
//! operations), so no read crosses a write.
// Adapted: see docs/credits.md.

use super::{Bin, Effect, Inst, Module, Op, Scope, Term, TypeDef, V, for_each_operand, successors};
use crate::det::HashMap;
use crate::emit::bitcode::Attr;

/// The least an arm costs ([`Module::arm_cost`]) for a branch on a condition alike in the wave, and
/// for one that asks the wave.
const ALIKE_COST: u32 = 16;
const ASKED_COST: u32 = 24;
/// The least instructions of an arm that reads little.
const ALIKE_INSTS: usize = 10;
const ASKED_INSTS: usize = 18;
const SELECTS_MOST: usize = 16;
const SCANNED_MOST: usize = 192;
const GATES_MOST: usize = 16;
const BLOCKS_MOST: usize = 2048;

/// What goes behind a branch of one block: the selects at `at` of its body, and the instructions
/// `moved` ahead of them (in their order), for the side the selects take where `cond` is `side`.
struct Gate {
    cond: V,
    side: bool,
    alike: bool,
    at: std::ops::Range<usize>,
    moved: Vec<u32>,
}

impl Module {
    /// Puts work behind branches as the module's notes say; how many branches.
    pub(crate) fn gate_work(&mut self) -> usize {
        if self.pixel || self.blocks.is_empty() || self.blocks.len() > BLOCKS_MOST {
            return 0;
        }
        let uniform = self.uniform_analysis(Scope::plain());
        let effects = self.effects();
        let mut uses = vec![0usize; self.insts.len()];
        for block in &self.blocks {
            for &id in block.phis.iter().chain(&block.body) {
                for_each_operand(&self.insts[id as usize].op, |v| {
                    if let V::Inst(i) = v {
                        uses[i as usize] += 1;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(i), ..)) = block.term {
                uses[i as usize] += 1;
            }
        }
        let mut gates = 0;
        for b in 0..self.blocks.len() {
            if gates == GATES_MOST {
                break;
            }
            if self.blocks[b].term.is_none() {
                continue;
            }
            let body = &self.blocks[b].body;
            let mut best: Option<(u32, Gate)> = None;
            let mut start = 0;
            while start < body.len() {
                let Op::Select(cond @ V::Inst(_), ..) = self.insts[body[start] as usize].op else {
                    start += 1;
                    continue;
                };
                let same = |id: &u32| matches!(self.insts[*id as usize].op, Op::Select(c, ..) if c == cond);
                let at = start..start + body[start..].iter().take(SELECTS_MOST).take_while(|id| same(id)).count();
                start = at.end;
                let plain = |&id: &u32| {
                    matches!(
                        self.types[self.insts[id as usize].ty.0 as usize],
                        TypeDef::Int(32) | TypeDef::Int(1) | TypeDef::Float
                    )
                };
                if !body[at.clone()].iter().all(plain) {
                    continue;
                }
                let alike = uniform.reducible() && uniform.is_wave_at(cond, b);
                for side in [true, false] {
                    if let Some((moved, cost)) = self.arm_of(body, at.clone(), cond, side, alike, &uses, &effects)
                        && best.as_ref().is_none_or(|(most, _)| cost > *most)
                    {
                        best = Some((cost, Gate { cond, side, alike, at: at.clone(), moved }));
                    }
                }
            }
            if let Some((_, gate)) = best {
                self.split_at_gate(b, gate, &mut uses);
                gates += 1;
            }
        }
        gates
    }

    /// The instructions of `body` that only serve the side the selects at `at` take where `cond` is
    /// `side`, in their order, and what they cost; none where that is not worth a branch.
    #[allow(clippy::too_many_arguments)]
    fn arm_of(
        &self,
        body: &[u32],
        at: std::ops::Range<usize>,
        cond: V,
        side: bool,
        alike: bool,
        uses: &[usize],
        effects: &[Effect],
    ) -> Option<(Vec<u32>, u32)> {
        let selects = &body[at.clone()];
        let mut needed: HashMap<u32, usize> = HashMap::default();
        for &id in selects {
            let Op::Select(_, t, f) = self.insts[id as usize].op else { return None };
            // (the selects become joins side by side: none may read another)
            if [t, f].iter().any(|v| matches!(v, V::Inst(i) if selects.contains(i))) {
                return None;
            }
            if let V::Inst(i) = if side { t } else { f } {
                *needed.entry(i).or_default() += 1;
            }
        }
        let (mut moved, mut cost, mut reads) = (Vec::new(), 0u32, 0u32);
        let mut texture = false;
        for &id in body[..at.start].iter().rev().take(SCANNED_MOST) {
            let Some(of) = self.arm_cost(id, effects) else { break };
            if V::Inst(id) == cond || needed.get(&id) != Some(&uses[id as usize]) {
                continue;
            }
            moved.push(id);
            cost += of;
            reads += u32::from(of >= 4);
            texture |= of >= 10;
            for_each_operand(&self.insts[id as usize].op, |v| {
                if let V::Inst(i) = v {
                    *needed.entry(i).or_default() += 1;
                }
            });
        }
        let worth = if alike {
            cost >= ALIKE_COST && (reads > 0 || moved.len() >= ALIKE_INSTS)
        } else {
            cost >= ASKED_COST && (texture || reads >= 3 || moved.len() >= ASKED_INSTS)
        };
        moved.reverse();
        worth.then_some((moved, cost))
    }

    /// What instruction `id` costs, where a lane may leave it out: 10 for a texture, 4 for a buffer.
    fn arm_cost(&self, id: u32, effects: &[Effect]) -> Option<u32> {
        if matches!(self.class(effects, id), Effect::Writes | Effect::Lanes) {
            return None;
        }
        let Op::Call(f, args) = &self.insts[id as usize].op else {
            return matches!(self.insts[id as usize].op, Op::Bin(..) | Op::Cast(..) | Op::Cmp(..) | Op::Extract(..) | Op::Select(..))
                .then_some(1);
        };
        let name = self.funcs[*f as usize].name.strip_prefix("dx.op.")?;
        // (an overload's type goes after the last dot)
        let op = name.split_once('.').map_or(name, |(op, _)| op);
        let code = args.first().and_then(|&v| self.int_k(v)).map(|(_, k)| k);
        Some(match op {
            "textureLoad" | "sampleLevel" | "sampleCmpLevelZero" | "textureGather" | "textureGatherCmp" => 10,
            "rawBufferLoad" | "bufferLoad" => 4,
            "cbufferLoadLegacy" | "cbufferLoad" | "dot2" | "dot3" | "dot4" => 2,
            // (derivatives are unary operations 83 to 86)
            "unary" if matches!(code, Some(83..=86)) => return None,
            "unary" if matches!(code, Some(12..=25)) => 2,
            "tertiary" if !name.ends_with(".i32") => 2,
            "createHandleFromBinding" | "createHandleFromHeap" | "annotateHandle" | "getDimensions" | "unary" | "binary"
            | "tertiary" | "unaryBits" | "isSpecialFloat" | "legacyF16ToF32" | "legacyF32ToF16" => 1,
            _ => return None,
        })
    }

    /// Splits block `b` at `gate`: the block up to the selects, the arm, and a join with the rest.
    fn split_at_gate(&mut self, b: usize, gate: Gate, uses: &mut [usize]) {
        let (arm, join) = (self.new_block(), self.new_block());
        let mut body = std::mem::take(&mut self.blocks[b].body);
        self.blocks[join].body = body.split_off(gate.at.end);
        let selects = body.split_off(gate.at.start);
        let mut moving = gate.moved.iter().copied().peekable();
        body.retain(|id| moving.next_if_eq(id).is_none());
        self.blocks[b].body = body;
        self.blocks[arm].body = gate.moved;
        // (the block may go back to itself: its own joins too are entered from `join` now)
        let term = self.blocks[b].term.take();
        for &to in successors(term).iter() {
            for at in 0..self.blocks[to].phis.len() {
                let phi = self.blocks[to].phis[at];
                if let Op::Phi(from) = &mut self.insts[phi as usize].op {
                    from.iter_mut().filter(|(_, from)| *from == b).for_each(|(_, from)| *from = join);
                }
            }
        }
        self.blocks[join].term = term;
        self.blocks[arm].term = Some(Term::Br(join));
        let mut count = |v: V| {
            if let V::Inst(i) = v
                && let Some(n) = uses.get_mut(i as usize)
            {
                *n += 1;
            }
        };
        let add = |m: &mut Self, block: usize, ty, op| {
            m.insts.push(Inst { ty, op });
            let id = m.insts.len() as u32 - 1;
            m.blocks[block].body.push(id);
            V::Inst(id)
        };
        if gate.alike {
            let (yes, no) = if gate.side { (arm, join) } else { (join, arm) };
            self.blocks[b].term = Some(Term::CondBr(gate.cond, yes, no));
        } else {
            let (bit, word) = (self.int(1), self.int(32));
            let held = if gate.side {
                gate.cond
            } else {
                let yes = self.bool(true);
                add(self, b, bit, Op::Bin(Bin::Xor, gate.cond, yes, 0))
            };
            count(gate.cond);
            let ty = self.func_ty(bit, vec![word, bit]);
            self.ptr(ty);
            let V::Func(any) = self.function("dx.op.waveAnyTrue", ty, Some(Attr::NoUnwind), false) else { unreachable!() };
            let code = self.i32(113);
            let any = add(self, b, bit, Op::Call(any, vec![code, held]));
            self.blocks[b].term = Some(Term::CondBr(any, arm, join));
        }
        for &id in &selects {
            let ty = self.insts[id as usize].ty;
            let Op::Select(cond, t, f) = self.insts[id as usize].op else { unreachable!() };
            let (taken, other) = if gate.side { (t, f) } else { (f, t) };
            let taken = if gate.alike {
                taken
            } else {
                count(other);
                add(self, arm, ty, Op::Select(cond, t, f))
            };
            self.insts[id as usize].op = Op::Phi(vec![(taken, arm), (other, b)]);
        }
        self.blocks[join].phis = selects;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::bitcode::pred;
    use crate::emit::shader::Shader;

    /// `sum` of `n` multiply-adds of `x` in block `b`.
    fn work(s: &mut Shader, b: usize, x: V, n: usize) -> V {
        let one = s.m.f32(1.0f32.to_bits());
        (0..n).fold(x, |sum, _| s.op(b, "tertiary.f32", Attr::ReadNone, s.t.f32, 46, &[sum, x, one]))
    }

    fn lane(s: &mut Shader, b: usize) -> V {
        s.op(b, "waveGetLaneIndex", Attr::ReadNone, s.t.i32, 111, &[])
    }

    /// The operands of the calls of `name` in block `b`.
    fn calls(s: &Shader, b: usize, name: &str) -> usize {
        let named = |id: &&u32| matches!(&s.m.insts[**id as usize].op, Op::Call(f, _) if s.m.funcs[*f as usize].name == name);
        s.m.blocks[b].body.iter().filter(named).count()
    }

    #[test]
    fn work_for_some_lanes_runs_where_one_of_them_is_in_the_wave() {
        for side in [true, false] {
            let mut s = Shader::new(false);
            let b = s.entry;
            let [px, p0, p1] = ["x", "o0", "o1"].map(|n| s.m.global(n, s.t.f32, 3));
            let x = s.m.load(b, px);
            let (l, zero, none) = (lane(&mut s, b), s.m.i32(0), s.m.f32(0));
            let cond = s.m.cmp(b, pred::NE, l, zero);
            let sum = work(&mut s, b, x, 20);
            let root = s.op(b, "unary.f32", Attr::ReadNone, s.t.f32, 24, &[sum]);
            let pick = |s: &mut Shader, v| if side { s.m.select(b, cond, v, none) } else { s.m.select(b, cond, none, v) };
            let (a, c) = (pick(&mut s, root), pick(&mut s, sum));
            s.m.store(b, p0, a);
            s.m.store(b, p1, c);
            s.m.terminate(b, Term::Ret);
            let before = s.m.blocks.len();
            assert_eq!(s.m.gate_work(), 1);
            let (arm, join) = (before, before + 1);
            assert_eq!(calls(&s, b, "dx.op.waveAnyTrue"), 1);
            assert_eq!((calls(&s, b, "dx.op.tertiary.f32"), calls(&s, arm, "dx.op.tertiary.f32")), (0, 20));
            let kept = s.m.blocks[arm].body.iter().filter(|&&id| matches!(s.m.insts[id as usize].op, Op::Select(of, ..) if of == cond));
            assert_eq!((kept.count(), s.m.blocks[join].phis.len()), (2, 2), "a lane where it does not hold keeps its side");
            s.m.verify().expect("a sound module");
        }
    }

    #[test]
    fn a_condition_alike_in_the_wave_is_branched_on() {
        let mut s = Shader::new(false);
        let b = s.entry;
        let (px, po) = (s.m.global("x", s.t.f32, 3), s.m.global("o", s.t.f32, 3));
        let x = s.m.load(b, px);
        let (l, zero, none) = (lane(&mut s, b), s.m.i32(0), s.m.f32(0));
        let lone = s.m.cmp(b, pred::EQ, l, zero);
        let any = s.op(b, "waveAnyTrue", Attr::NoUnwind, s.t.i1, 113, &[lone]);
        let sum = work(&mut s, b, x, 20);
        let out = s.m.select(b, any, sum, none);
        s.m.store(b, po, out);
        s.m.terminate(b, Term::Ret);
        let arm = s.m.blocks.len();
        assert_eq!(s.m.gate_work(), 1);
        assert_eq!(calls(&s, b, "dx.op.waveAnyTrue"), 1, "no question of its own");
        assert!(matches!(s.m.blocks[b].term, Some(Term::CondBr(c, yes, _)) if c == any && yes == arm));
        s.m.verify().expect("a sound module");
    }

    /// Not across a store; not what something else reads; not for little work; not in a pixel program.
    #[test]
    fn work_that_must_stay_stays() {
        for case in 0..4 {
            let mut s = Shader::new(case == 3);
            s.m.set_pixel(case == 3);
            let b = s.entry;
            let [px, p0, p1] = ["x", "o0", "o1"].map(|n| s.m.global(n, s.t.f32, 3));
            let x = s.m.load(b, px);
            let (l, zero, none) = (lane(&mut s, b), s.m.i32(0), s.m.f32(0));
            let cond = s.m.cmp(b, pred::NE, l, zero);
            let sum = work(&mut s, b, x, if case == 2 { 4 } else { 20 });
            if case == 0 {
                s.m.store(b, p1, none);
            }
            let out = s.m.select(b, cond, sum, none);
            s.m.store(b, p0, out);
            if case == 1 {
                s.m.store(b, p1, sum);
            }
            s.m.terminate(b, Term::Ret);
            assert_eq!(s.m.gate_work(), 0, "case {case}");
        }
    }

    /// A block that goes back to itself: its joins are entered from the block behind the arm.
    #[test]
    fn a_loop_of_one_block_goes_on_from_the_join() {
        let mut s = Shader::new(false);
        let entry = s.entry;
        let (body, exit) = (s.m.new_block(), s.m.new_block());
        let (px, po) = (s.m.global("x", s.t.f32, 3), s.m.global("o", s.t.f32, 3));
        let x = s.m.load(entry, px);
        let (zero, one, four, none) = (s.m.i32(0), s.m.i32(1), s.m.i32(4), s.m.f32(0));
        s.m.terminate(entry, Term::Br(body));
        s.m.insts.push(Inst { ty: s.t.i32, op: Op::Phi(vec![(zero, entry)]) });
        let n = s.m.insts.len() as u32 - 1;
        s.m.blocks[body].phis.push(n);
        let l = lane(&mut s, body);
        let cond = s.m.cmp(body, pred::NE, l, V::Inst(n));
        let sum = work(&mut s, body, x, 20);
        let out = s.m.select(body, cond, sum, none);
        s.m.store(body, po, out);
        let next = s.m.bin(body, Bin::Add, V::Inst(n), one);
        let more = s.m.cmp(body, pred::IULT, next, four);
        if let Op::Phi(from) = &mut s.m.insts[n as usize].op {
            from.push((next, body));
        }
        s.m.terminate(body, Term::CondBr(more, body, exit));
        s.m.terminate(exit, Term::Ret);
        let join = s.m.blocks.len() + 1;
        assert_eq!(s.m.gate_work(), 1);
        assert!(matches!(&s.m.insts[n as usize].op, Op::Phi(from) if from[..] == [(zero, entry), (next, join)]));
        s.m.verify().expect("a sound module");
    }
}
