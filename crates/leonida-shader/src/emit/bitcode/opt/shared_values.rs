//! Values that do not depend on where they run, made once, for AMD hosts
//! ([`crate::emit::amd::PLACE_VALUES`]): in a compute program that repeats much of its
//! arithmetic in sibling branches (a cell index and its bounds tests, made again on each way
//! through a search tree), every instruction whose value does not depend on where it runs
//! and that cannot trap is placed up, in the block that makes the last of its operands,
//! where [`REUSE`] makes the copies one, then down, in the lowest block that dominates its
//! readers, never into a loop, and not below a call that may read it in another lane.
//!
//! What it is for: `CS_ScreenProbes_ActivateRays` ([`ACTIVATE_RAYS`]) needed more registers
//! than there are, and AMD's compiler kept the rest in memory: 133 ms a frame on an RX 6600
//! XT, 1.6 with it; 0.72 ms on an RX 7900 GRE, under 0.12 with it (both measured elsewhere,
//! not by us).
// Adapted: see docs/credits.md.

use super::*;

mod check;

/// The least share of a program's instructions, in percent, that placing its values must
/// make one with another for the placement to be kept.
const LEAST_SHARE: usize = 20;

/// The least number of a program's instructions that placing its values must make one with
/// another for it to be kept: smaller programs that reach the share had no registers in
/// memory, and used more of them with their values held over more of the program.
const LEAST_MERGED: usize = 3000;

/// `CS_ScreenProbes_ActivateRays`: kept whatever the estimate of its registers says, and on
/// RX 6000 cards with its lane masks shared between blocks, as it was measured.
const ACTIVATE_RAYS: u64 = 0x39f0_e9ae_b156_a61c;

/// What became of a program the pass looked at past its size ([`reported`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Kept: its instructions before and after, its register estimate before and after, and
    /// what the check of the moves found.
    Kept { insts: [usize; 2], peak: [usize; 2], check: Result<(), String> },
    /// Put back: too few values became one.
    Few { insts: [usize; 2] },
    /// Put back: more registers live at once than before, by the estimate.
    Pressure { peak: [usize; 2] },
    /// Not tried: more loops than the pass counts.
    Loops,
}

thread_local! {
    static REPORT: std::cell::RefCell<Option<Vec<(u64, Placement)>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` and gives what the pass did in it, every kept placement checked against the
/// program before it: for `leonida translate --list`.
pub fn reported<R>(f: impl FnOnce() -> R) -> (R, Vec<(u64, Placement)>) {
    let before = REPORT.replace(Some(Vec::new()));
    let made = f();
    (made, REPORT.replace(before).unwrap_or_default())
}

fn reporting() -> bool {
    REPORT.with_borrow(Option::is_some)
}

fn report(what: Placement) {
    REPORT.with_borrow_mut(|r| {
        if let Some(all) = r {
            all.push((crate::emit::by_hash::current_hash(), what));
        }
    });
}

/// The depth of each block in the dominator tree (`usize::MAX`: not reached).
fn depths(tree: &Tree) -> Vec<usize> {
    let mut depth = vec![usize::MAX; tree.idom.len()];
    depth[0] = 0;
    // (a block comes after its dominator in reverse postorder)
    for &b in &tree.order[1..] {
        depth[b] = depth[tree.idom[b]] + 1;
    }
    depth
}

/// The lowest block that dominates both `a` and `b`.
fn common(tree: &Tree, depth: &[usize], mut a: usize, mut b: usize) -> usize {
    while a != b {
        if depth[a] >= depth[b] {
            a = tree.idom[a];
        } else {
            b = tree.idom[b];
        }
    }
    a
}

/// Per reached block, the natural loops it is in, one bit each; `None` for more loops than
/// there are bits.
fn loops_of(tree: &Tree) -> Option<Vec<u64>> {
    let mut loops = vec![0u64; tree.idom.len()];
    let mut count = 0;
    for &h in &tree.order {
        let mut todo: Vec<usize> = tree.preds[h].iter().copied().filter(|&p| tree.dominates(h, p)).collect();
        if todo.is_empty() {
            continue;
        }
        if count == u64::BITS {
            return None;
        }
        let bit = 1u64 << count;
        count += 1;
        loops[h] |= bit;
        while let Some(b) = todo.pop() {
            if loops[b] & bit == 0 {
                loops[b] |= bit;
                todo.extend(&tree.preds[b]);
            }
        }
    }
    Some(loops)
}

impl Module {
    /// Whether instruction `i` is boolean logic between lane conditions: on RX 6000 cards
    /// such a mask is not shared between blocks ([`crate::emit::amd::LOCAL_LANE_MASKS`]).
    pub(super) fn is_lane_mask(&self, i: u32) -> bool {
        let inst = &self.insts[i as usize];
        matches!(inst.op, Op::Bin(Bin::And | Bin::Or | Bin::Xor, ..))
            && matches!(self.types[inst.ty.0 as usize], TypeDef::Int(1))
    }

    /// Whether a `dx.op.*` call is arithmetic on its arguments alone, safe to run where the
    /// program did not: no resource, input, memory or other lane, and no trap on any bits.
    fn runs_anywhere(&self, name: &str, args: &[V]) -> bool {
        let code = args.first().and_then(|&op| self.int_k(op)).map(|(_, code)| code);
        match name.split('.').next().unwrap_or(name) {
            // (the derivatives, 83 to 86, read the lanes beside)
            "unary" => matches!(code, Some(6..=30)),
            // FMax, FMin, IMax, IMin, UMax, UMin
            "binary" => matches!(code, Some(35..=40)),
            "unaryBits" | "tertiary" | "quaternary" | "isSpecialFloat" | "legacyF16ToF32" | "legacyF32ToF16"
            | "bitcastI16toF16" | "bitcastF16toI16" | "makeDouble" | "splitDouble" | "dot2AddHalf" | "dot2"
            | "dot3" | "dot4" => true,
            _ => false,
        }
    }

    /// Whether instruction `i` gives the same value wherever it runs and cannot trap there:
    /// arithmetic but integer division and remainder (a divisor a branch kept from zero
    /// would no longer be), compares, selects, field extracts, casts but a float to integer
    /// one (not defined out of range, so it stays behind the branch that guards it) and the
    /// calls of [`Self::runs_anywhere`]. No memory, no handle, no wave operation, no
    /// derivative. A shift by the width or more has no defined result but does not trap, and
    /// each reader reads it where it read it before.
    fn placeable(&self, effects: &[Effect], i: u32) -> bool {
        if self.class(effects, i) != Effect::Pure {
            return false;
        }
        match &self.insts[i as usize].op {
            Op::Bin(b, ..) => !matches!(b, Bin::UDiv | Bin::SDiv | Bin::URem),
            Op::Cast(c, _) => !matches!(c, Cast::FpToUi | Cast::FpToSi),
            Op::Cmp(..) | Op::Select(..) | Op::Extract(..) => true,
            Op::Call(f, args) => self.funcs[*f as usize]
                .name
                .strip_prefix("dx.op.")
                .is_some_and(|name| self.runs_anywhere(name, args)),
            _ => false,
        }
    }

    /// Whether the call of `f` reads each operand in the lane that runs it and in no other,
    /// so that an operand may be made in the call's own block: the calls of
    /// [`Self::runs_anywhere`], the reads and writes of memory and of textures at a place or
    /// an explicit level, handles, ray queries, and the wave operations over the lanes that
    /// run the call. Any other call is taken to read other lanes: a read of a named lane or
    /// of the quad, a sample or a level of detail that takes derivatives, a derivative, and
    /// every call not named here.
    fn reads_own_lane(&self, f: u32, args: &[V]) -> bool {
        let Some(name) = self.funcs[f as usize].name.strip_prefix("dx.op.") else { return false };
        if self.runs_anywhere(name, args) {
            return true;
        }
        let base = name.split('.').next().unwrap_or(name);
        matches!(
            base,
            "bufferLoad"
                | "bufferStore"
                | "rawBufferLoad"
                | "rawBufferStore"
                | "textureLoad"
                | "textureStore"
                | "textureGather"
                | "textureGatherCmp"
                | "sampleLevel"
                | "sampleGrad"
                | "sampleCmpLevelZero"
                | "sampleCmpLevel"
                | "getDimensions"
                | "cbufferLoadLegacy"
                | "createHandle"
                | "createHandleFromHeap"
                | "createHandleFromBinding"
                | "annotateHandle"
                | "atomicBinOp"
                | "atomicCompareExchange"
                | "waveReadLaneFirst"
                | "waveActiveOp"
                | "waveActiveBit"
                | "waveActiveAllEqual"
                | "waveActiveBallot"
                | "waveAllTrue"
                | "waveAnyTrue"
                | "waveAllOp"
                | "wavePrefixOp"
                | "allocateRayQuery"
                | "barrier"
        ) || base.starts_with("rayQuery_")
    }

    /// How many instructions have an effect or are read by one that has, transitively. The
    /// module is left as it was.
    fn live_count(&mut self) -> usize {
        let saved = self.blocks.clone();
        self.drop_dead_insts();
        let count = self.blocks.iter().map(|b| b.body.len()).sum();
        self.blocks = saved;
        count
    }

    /// [`Self::place_values`] and the merge that follows it, kept only where they make at
    /// least [`LEAST_SHARE`] percent of the program's instructions, and at least
    /// [`LEAST_MERGED`] of them, one with another, and where no more registers are live at
    /// once than before by the estimate ([`Self::register_peak`]). A program below any of
    /// these is put back as it was. Returns whether the module changed.
    pub(super) fn place_shared_values(&mut self, passes: u32) -> bool {
        self.place_shared_values_from(passes, LEAST_MERGED, LEAST_SHARE)
    }

    pub(super) fn place_shared_values_from(&mut self, passes: u32, least_merged: usize, least_share: usize) -> bool {
        if passes & REUSE == 0 || self.blocks.len() < 2 {
            return false;
        }
        // (even with every instruction live, a smaller program does not reach the number)
        if self.blocks.iter().map(|b| b.body.len()).sum::<usize>() < least_merged {
            return false;
        }
        let before = self.live_count();
        if before < least_merged {
            return false;
        }
        let measured = crate::emit::by_hash::current_hash() == ACTIVATE_RAYS;
        self.local_masks = !measured && crate::emit::amd::LOCAL_LANE_MASKS.on();
        let peak = self.register_peak();
        let mut what = None;
        let kept = self.checked_rewrite(|m| {
            let old = reporting().then(|| (m.insts.clone(), m.blocks.clone()));
            match m.place_values(passes) {
                None => what = Some(Placement::Loops),
                Some(false) => {}
                Some(true) => {
                    m.merge(passes & (REUSE | FIXED), &mut None);
                    let after = m.live_count();
                    let merged = before.saturating_sub(after);
                    if merged < least_merged || merged * 100 < before * least_share {
                        what = Some(Placement::Few { insts: [before, after] });
                        return false;
                    }
                    let check = old.map_or(Ok(()), |(insts, blocks)| m.check_placement(&insts, &blocks, passes));
                    m.merge(passes, &mut None);
                    m.drop_dead_insts();
                    let peak = [peak, m.register_peak()];
                    if !measured && peak[1] > peak[0] {
                        what = Some(Placement::Pressure { peak });
                        return false;
                    }
                    what = Some(Placement::Kept { insts: [before, after], peak, check });
                    return true;
                }
            }
            false
        });
        self.local_masks = false;
        if let Some(what) = what {
            report(what);
        }
        if kept && passes & FOLD != 0 {
            // The merge can leave a branch on a negated test, which AMD's driver may take
            // the wrong way.
            self.branch_on_plain_conditions();
        }
        kept
    }

    /// Places every [`Self::placeable`] instruction once, between its operands and its
    /// readers. First up, to the block that makes the last of its operands (never into a
    /// loop it was not in): the same arithmetic made again in sibling branches then stands
    /// in one block, and the merge makes it one value. Then down, to the lowest block that
    /// dominates every reader, or the one above that in the fewest loops (never into a loop
    /// the upper place was not in): a value one branch reads is made in that branch and
    /// crosses no other block. What a call reads does not go down unless the call is known
    /// to read its operands in its own lane alone ([`Self::reads_own_lane`]): any other may
    /// read it in lanes that do not run the reader's block, and those have the value only
    /// where every lane made it.
    ///
    /// Exact: only moves, of instructions whose value does not depend on where they run and
    /// that cannot trap; each stays below its operands and above its readers. After C. Click,
    /// "Global code motion / global value numbering" (PLDI 1995). Whether anything moved;
    /// `None`, and nothing did, for a program of more loops than are counted.
    fn place_values(&mut self, passes: u32) -> Option<bool> {
        let effects = self.effects();
        let tree = self.dominator_tree();
        let depth = depths(&tree);
        let loops = loops_of(&tree)?;
        // Of the instructions that stand in a block alone.
        let mut placeable = vec![false; self.insts.len()];
        for &b in &tree.order {
            for &i in &self.blocks[b].body {
                placeable[i as usize] = self.placeable(&effects, i) && !(self.local_masks && self.is_lane_mask(i));
            }
        }
        let block_of = |m: &Self| {
            let mut made_in = vec![usize::MAX; m.insts.len()];
            for &b in &tree.order {
                for &i in m.blocks[b].phis.iter().chain(&m.blocks[b].body) {
                    made_in[i as usize] = b;
                }
            }
            made_in
        };
        // Up: to the block of the operand made last.
        let mut made_in = block_of(self);
        let mut changed = false;
        for &b in &tree.order[1..] {
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut stay = Vec::with_capacity(body.len());
            for i in body {
                let mut to = None::<usize>;
                let mut ok = placeable[i as usize];
                if ok {
                    for_each_operand(&self.insts[i as usize].op, |v| {
                        if let V::Inst(d) = v {
                            let at = made_in[d as usize];
                            if at == usize::MAX {
                                ok = false;
                            } else if to.is_none_or(|t| depth[at] > depth[t]) {
                                to = Some(at);
                            }
                        }
                    });
                }
                match to {
                    Some(to) if ok && to != b && loops[to] & !loops[b] == 0 => {
                        made_in[i as usize] = to;
                        // After everything there: its operands, and what went up before it.
                        self.blocks[to].body.push(i);
                        changed = true;
                    }
                    _ => stay.push(i),
                }
            }
            self.blocks[b].body = stay;
        }
        // Equal instructions that now stand in one block, or one above the other, are one.
        if changed {
            self.merge(passes & (REUSE | FIXED), &mut None);
        }
        // Down: per instruction, the instructions that read it, and the blocks that read it
        // at their end (a branch, or a join of a block below).
        let mut made_in = block_of(self);
        let mut readers: Vec<Vec<u32>> = vec![Vec::new(); self.insts.len()];
        let mut ends: Vec<Vec<usize>> = vec![Vec::new(); self.insts.len()];
        let mut stays = vec![false; self.insts.len()];
        for &b in &tree.order {
            for &p in &self.blocks[b].phis {
                if let Op::Phi(incoming) = &self.insts[p as usize].op {
                    for &(v, from) in incoming {
                        if let V::Inst(d) = v {
                            ends[d as usize].push(from);
                        }
                    }
                }
            }
            for &i in &self.blocks[b].body {
                let across =
                    matches!(&self.insts[i as usize].op, Op::Call(f, args) if !self.reads_own_lane(*f, args));
                for_each_operand(&self.insts[i as usize].op, |v| {
                    if let V::Inst(d) = v {
                        readers[d as usize].push(i);
                        stays[d as usize] |= across;
                    }
                });
            }
            if let Some(Term::CondBr(V::Inst(c), ..)) = self.blocks[b].term {
                ends[c as usize].push(b);
            }
        }
        // Blocks from the bottom, instructions from the end: a reader has its new place
        // before what it reads looks for its own.
        for &b in tree.order.iter().rev() {
            let body = std::mem::take(&mut self.blocks[b].body);
            let mut stay = Vec::with_capacity(body.len());
            for &i in body.iter().rev() {
                let mut low = None::<usize>;
                // (an instruction the merge made is not looked at)
                let mut ok = placeable.get(i as usize) == Some(&true) && !stays[i as usize];
                if ok {
                    let read_in = readers[i as usize].iter().map(|&r| made_in[r as usize]);
                    for u in ends[i as usize].iter().copied().chain(read_in) {
                        if u == usize::MAX || tree.idom[u] == usize::MAX {
                            ok = false;
                            break;
                        }
                        low = Some(low.map_or(u, |l| common(&tree, &depth, l, u)));
                    }
                }
                let Some(low) = low.filter(|_| ok) else {
                    stay.push(i);
                    continue;
                };
                // From there up to the old place: the lowest block in the fewest loops.
                let (mut best, mut at) = (low, low);
                while at != b {
                    let up = tree.idom[at];
                    if up == at {
                        // The old place is not above the readers: it stays.
                        best = b;
                        break;
                    }
                    at = up;
                    if loops[at].count_ones() < loops[best].count_ones() {
                        best = at;
                    }
                }
                if best == b || loops[best] & !loops[b] != 0 {
                    stay.push(i);
                } else {
                    made_in[i as usize] = best;
                    // That block is done: the value goes first there, before its readers and
                    // before the readers that came down ahead of it.
                    self.blocks[best].body.insert(0, i);
                    changed = true;
                }
            }
            stay.reverse();
            self.blocks[b].body = stay;
        }
        Some(changed)
    }
}

#[cfg(test)]
mod tests;
