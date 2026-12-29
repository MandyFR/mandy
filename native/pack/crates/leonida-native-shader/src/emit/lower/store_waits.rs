//! The waits for stores the console's compiler left standing alone.
//!
//! On the console a thread group of 64 or fewer is one wave, whose lanes move together. Its
//! compiler takes such a group's `s_barrier` out and leaves what stood before it: the wait until
//! the wave's stores have landed (`s_waitcnt_vscnt null, 0`). The translation drops every wait
//! ([`crate::ir`]), which is right beside an `s_barrier`, whose lowering orders the views as well.
//! A wait that stands alone was all that kept the loads behind it from the stores ahead of it. D3D
//! promises no order there: a driver may move a load ahead of a store of the same view, or keep
//! the store in a cache, and where the group is two host waves the second may load before the first
//! has stored.
//!
//! Such a wait with a store on a way to it and an access to a view on a way from it stays:
//! - where every thread of a group of one console wave passes as often as the others, a group
//!   barrier with a fence of the views;
//! - elsewhere a fence of the views alone: a thread that never comes would hold the group.
//! (Origin: docs/credits.md of the classic renderer.)

use std::collections::HashMap;

use super::{Lower, Parts, all_lane_blocks, lane_regions, own_loop_tests};
use crate::HwStage;
use crate::emit::bitcode::Attr;
use crate::gfx10::{self, Fields, Instruction};
use crate::ir::{Inst, Program, dropped};
use crate::native::StageIo;
use crate::structure::Structured;

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the waits are dropped, as they were.
    pub(in crate::emit) static TEST_DROPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn store_waits() -> bool {
    #[cfg(test)]
    if TEST_DROPPED.get() {
        return false;
    }
    true
}

/// `s_waitcnt_vscnt null, 0`.
const STORES_DONE: u32 = 0xBBFD_0000;
/// `dx.op.barrier`'s modes: the views, and the wait of the whole group with both fences.
pub(super) const VIEWS: u32 = 2;
pub(super) const GROUP_AND_VIEWS: u32 = 1 | VIEWS | 8;

/// The byte offsets of the waits for stores in `code` with no `s_barrier` beside them.
fn alone(code: &[Instruction]) -> Vec<usize> {
    let counts = |i: &&Instruction| i.name().is_none_or(|name| !dropped(name));
    let barrier = |i: Option<&Instruction>| i.and_then(Instruction::name) == Some("s_barrier");
    (0..code.len())
        .filter(|&n| code[n].words[..] == [STORES_DONE])
        .filter(|&n| {
            !barrier(code[..n].iter().rfind(counts)) && !barrier(code[n + 1..].iter().find(counts))
        })
        .map(|n| code[n].offset)
        .collect()
}

/// Per IR block: the test of a loop each lane leaves on its own ([`own_loop_tests`]), or a block
/// of its region, which only the lanes still going around run (the loop's other blocks). The
/// threads of a group pass through each of them a different number of times. None with an
/// indirect exit.
fn own_loop_blocks(st: &Structured) -> Option<Vec<bool>> {
    let tests = own_loop_tests(st)?;
    let mut blocks = tests.clone();
    for (d, region) in lane_regions(st)? {
        if tests[d] {
            for (b, &inside) in region.iter().enumerate() {
                blocks[b] |= inside;
            }
        }
    }
    Some(blocks)
}

/// Whether `inst` writes to a view.
fn stores(inst: &Inst) -> bool {
    let view = match inst.fields {
        Fields::Image { .. } | Fields::Buffer { .. } => true,
        Fields::Flat { .. } => inst.name().starts_with("global_"),
        _ => false,
    };
    view && (inst.name().contains("store") || inst.name().contains("atomic"))
}

/// Whether what `inst` does to a view may not come ahead of a store before it.
fn follows(inst: &Inst) -> bool {
    let loads = match inst.fields {
        Fields::Image { .. } => inst.name().starts_with("image_load"),
        Fields::Buffer { .. } => inst.name().starts_with("buffer_load"),
        Fields::Flat { .. } => inst.name().starts_with("global_load"),
        _ => false,
    };
    loads || stores(inst)
}

/// The waits that stay in the program of `x`: the instruction each stands ahead of (its block, its
/// place there; past the last one where it ends the block) and its barrier's mode.
pub(super) fn kept(x: &Parts) -> HashMap<(usize, usize), u32> {
    let StageIo::Cs(cs) = &x.native.io else {
        return HashMap::new();
    };
    if x.native.stage != HwStage::Cs || !store_waits() {
        return HashMap::new();
    }
    let waits = gfx10::decode(&x.native.patched_code()).map_or(Vec::new(), |code| alone(&code));
    let one_wave = cs.threads.iter().product::<u32>() <= if x.native.wave64 { 64 } else { 32 };
    kept_of(&waits, x.p, x.st, one_wave)
}

/// [`kept`] of the waits at the offsets `waits` in `p`, whose group is `one_wave` of the console or
/// more.
fn kept_of(waits: &[usize], p: &Program, st: &Structured, one_wave: bool) -> HashMap<(usize, usize), u32> {
    let mut found = HashMap::new();
    if waits.is_empty() {
        return found;
    }
    // Whether an instruction `is` so on a way that leads on from block `from` by `step`.
    let on_a_way = |from: usize, step: &dyn Fn(usize) -> Vec<usize>, is: fn(&Inst) -> bool| {
        let mut seen = vec![false; p.blocks.len()];
        let mut next = step(from);
        while let Some(b) = next.pop() {
            if !std::mem::replace(&mut seen[b], true) {
                if p.blocks[b].insts.iter().any(is) {
                    return true;
                }
                next.extend(step(b));
            }
        }
        false
    };
    let before = |b: usize| p.blocks[b].preds.clone();
    let behind = |b: usize| p.blocks[b].exit.successors().to_vec();
    // Blocks are in the order of the code, then copies of some: one holds what lies from its
    // offset to the next offset a block has.
    let mut starts: Vec<usize> = p.blocks.iter().map(|b| b.offset).collect();
    starts.sort_unstable();
    let together = all_lane_blocks(st).zip(own_loop_blocks(st)).filter(|_| one_wave);
    for (b, block) in p.blocks.iter().enumerate() {
        let end = starts.iter().copied().find(|&at| at > block.offset).unwrap_or(usize::MAX);
        for &at in waits.iter().filter(|&&at| (block.offset..end).contains(&at)) {
            let i = block.insts.iter().position(|i| i.machine.offset > at).unwrap_or(block.insts.len());
            let (ahead, rest) = block.insts.split_at(i);
            let stored = ahead.iter().any(stores) || on_a_way(b, &before, stores);
            let used = rest.iter().any(follows) || on_a_way(b, &behind, follows);
            if stored && used {
                let all = together.as_ref().is_some_and(|(all, own)| all[b] && !own[b]);
                found.insert((b, i), if all { GROUP_AND_VIEWS } else { VIEWS });
            }
        }
    }
    found
}

impl Lower<'_> {
    /// The barrier that stands ahead of instruction `i` of block `b` (past the last one: at the
    /// block's end), if one does: a wait for stores that stays, or a place where the halves of the
    /// console's wave meet ([`super::super::by_hash::HALVES_MEET`]).
    pub(super) fn store_wait(&mut self, b: usize, i: usize) {
        let meet = || {
            let inst = self.x.p.blocks[b].insts.get(i)?;
            self.halves_meet.contains(&inst.machine.offset).then_some(GROUP_AND_VIEWS)
        };
        if let Some(mode) = self.store_waits.get(&(b, i)).copied().or_else(meet) {
            self.view_barrier(b, mode);
        }
    }

    /// `dx.op.barrier` of `mode` where block `b` is being lowered.
    pub(super) fn view_barrier(&mut self, b: usize, mode: u32) {
        self.close_span();
        if mode & 1 != 0 {
            self.meets.push(b);
        }
        let mode = self.s.m.i32(mode);
        let void = self.s.t.void;
        self.s.op(self.cur, "barrier", Attr::NoDuplicate, void, 80, &[mode]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ir, structure};

    const S_BARRIER: u32 = 0xBF8A_0000;
    const S_NOP: u32 = 0xBF80_0000;
    const S_ENDPGM: u32 = 0xBF81_0000;
    /// `v_cmp_gt_u32 vcc, 16, v0`, `s_and_saveexec_b64 s[2:3], vcc`, `s_mov_b64 exec, s[2:3]`.
    const FEW: [u32; 2] = [0x7C00_0000 | 0x0c4 << 17 | (128 + 16), 0xBE80_2400 | 2 << 16 | 106];
    const ALL: u32 = 0xBE80_0400 | 126 << 16 | 2;
    /// `s_cbranch_execz` over the next `n` dwords.
    const fn none_over(n: u32) -> u32 {
        0xBF88_0000 | n
    }
    /// `buffer_store_dword v1, v2, s[8:11], 0 offen` and `buffer_load_dword v3, v2, s[8:11], 0 offen`.
    const STORE: [u32; 2] = [0xE000_0000 | 0x1C << 18 | 1 << 12, 0x80 << 24 | 2 << 16 | 1 << 8 | 2];
    const LOAD: [u32; 2] = [0xE000_0000 | 0x0C << 18 | 1 << 12, 0x80 << 24 | 2 << 16 | 3 << 8 | 2];

    /// The modes of the waits kept in a program of `parts`, in its order.
    fn modes(one_wave: bool, parts: &[&[u32]]) -> Vec<u32> {
        let words: Vec<u32> = parts.concat().into_iter().chain([S_ENDPGM]).collect();
        let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let p = ir::build(&code, true, 8).expect("ir");
        let st = structure::structure(&p).expect("structure");
        let kept = kept_of(&alone(&gfx10::decode(&code).expect("code")), &p, &st, one_wave);
        let mut kept: Vec<_> = kept.into_iter().collect();
        kept.sort_unstable();
        kept.into_iter().map(|(_, mode)| mode).collect()
    }

    #[test]
    fn a_wait_between_a_store_and_an_access_stays() {
        const WAIT: &[u32] = &[STORES_DONE];
        assert_eq!(modes(true, &[&STORE, WAIT, &LOAD]), [GROUP_AND_VIEWS]);
        assert_eq!(modes(true, &[&STORE, WAIT, &STORE]), [GROUP_AND_VIEWS], "a store may not go ahead either");
        assert_eq!(modes(true, &[&STORE, WAIT, &LOAD, &STORE, WAIT, &LOAD]), [GROUP_AND_VIEWS; 2]);
        assert_eq!(modes(false, &[&STORE, WAIT, &LOAD]), [VIEWS], "other waves of the group may not come");
        assert_eq!(modes(true, &[&LOAD, WAIT, &LOAD]), [0; 0], "nothing stored before");
        assert_eq!(modes(true, &[&STORE, WAIT]), [0; 0], "nothing read behind");
        assert_eq!(modes(true, &[&STORE, &[S_NOP], &LOAD]), [0; 0], "no wait");
    }

    #[test]
    fn a_wait_beside_the_groups_barrier_is_the_barriers() {
        for beside in [&[STORES_DONE, S_BARRIER][..], &[STORES_DONE, S_NOP, S_BARRIER], &[S_BARRIER, STORES_DONE]] {
            assert_eq!(modes(true, &[&STORE, beside, &LOAD]), [0; 0]);
        }
    }

    #[test]
    fn a_wait_some_lanes_pass_by_holds_no_thread() {
        // Under a branch: the store and the load beside it, and those before and behind the branch.
        let inside: Vec<u32> = [&STORE[..], &[STORES_DONE], &LOAD].concat();
        let over = none_over(inside.len() as u32);
        assert_eq!(modes(true, &[&FEW, &[over], &inside, &[ALL]]), [VIEWS]);
        let alone = [STORES_DONE];
        assert_eq!(modes(true, &[&STORE, &FEW, &[none_over(1)], &alone, &[ALL], &LOAD]), [VIEWS]);
        // Behind it, where the lanes are together again.
        assert_eq!(modes(true, &[&FEW, &[none_over(2)], &STORE, &[ALL], &alone, &LOAD]), [GROUP_AND_VIEWS]);
    }
}
