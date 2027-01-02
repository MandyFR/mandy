//! The clean-up of [`super`] in parts, for AMD's cards, and for others where it is asked for (`emit::set_lean_parts`): the passes that hold for a wave of any width and that keep what
//! `emit::set_radeon` asks for. Each is exact: no float is folded, joined or reassociated (`fast_fp` is off while they run), so nothing here is as
//! `fast` lets it be.
//!
//! Left out, whatever they would bring:
//! - `lean_rewrite_interval_scan_loops`: it takes one word of its vote, which is 32 lanes;
//! - `lean_place_descriptors` and `lean_hoist_heap_handles`: a handle made above its branch is made by lanes whose place in the heap may be another,
//!   and AMD's compiler opens one place for all of them;
//! - `lean_collapse_invariant_wave_waterfalls`: it asks nothing about the handles in what it takes out of the loop;
//! - `lean_simplify_legacy_muls`: [`Module::relax_products`] does this with the whole program in view (`emit::lean_part::PRODUCTS`);
//! - `lean_contract_non_strict_fmad`, `lean_simplify_nextgen_idioms`: they ask for `fast` floats, and the driver joins a product and a sum itself;
//! - `lean_divide`: AMD's cards have no division of whole numbers, so the driver spells the one asked for out again, at greater length;
//! - `lean_narrow_barrier_modes`: `more`'s `drop_idle_uav_fences` counts the reads before a fence too;
//! - `lean_hoist_loop_invariant`, `lean_sink_and_rematerialize`, `lean_relieve_pressure`, `lean_sink_stage_inputs`, `lean_local_inputs`,
//!   `lean_guard_material_work`: they move code about for the registers and the scheduler of another maker's cards.
//!
//! What else goes by `emit::lean` and is no pass stays as without it: every view keeps its bound (`emit::shader`, `VIEW_LIMIT`), a pixel program does not
//! ask for its depth test early, normalized numbers are divided and not multiplied by a reciprocal, and our own programs are taken as they were.

use super::*;
use crate::emit::lean_part::{GUARDS as GUARDED, READS, REPEATED_TESTS, VALUES, WAVES};

/// All handles, reads and values are one across blocks, and nothing is moved.
const CONFIG: OptConfig = OptConfig {
    cse: CseScope::AllCrossBlock,
    dom_loads: true,
    hoist_heap_handles: false,
    licm: LicmMode::None,
    descriptors: DescMode::None,
    sink_remat: SinkRematMode::None,
    wide_shifted_loads: true,
};

impl Module {
    /// The passes that `parts` (`emit::lean_part`) names, in the order [`Self::optimise_lean`] has them. Behind `optimise_for`.
    pub(crate) fn optimise_lean_parts(&mut self, parts: u32) {
        let has = |part: u32| parts & part != 0;
        if parts & (VALUES | GUARDED | READS | WAVES | REPEATED_TESTS) == 0 || self.blocks.is_empty() {
            return;
        }
        let fast_fp = std::mem::replace(&mut self.fast_fp, false);
        let passes = [(VALUES, FOLD | REUSE | FACTS | INT_RANGE), (READS, LOADS | FIXED | DOM_LOADS), (WAVES, IDIOMS)]
            .into_iter()
            .filter(|&(part, _)| has(part))
            .fold(DEAD, |all, (_, passes)| all | passes);
        for _ in 0..6 {
            let mut changed = passes != DEAD && self.lean_merge(passes, CONFIG);
            if has(READS) {
                changed |= self.lean_fuse_cbuffer_rows(true);
            }
            if has(VALUES) {
                changed |= crate::emit::fields_once() && self.lean_take_fields_once();
                changed |= crate::emit::kills_forgotten() && self.lean_forget_killed();
                changed |= crate::emit::fractions_plain() && self.lean_plain_fractions();
                changed |= self.lean_simplify_select_trees();
                changed |= self.lean_narrow_guarded_selects();
                changed |= self.lean_prune();
                let effects = self.lean_effects();
                let reached = self.lean_drop_dead_insts(&effects);
                changed |= self.lean_simplify_cfg(Some(reached));
                changed |= crate::emit::outputs_once() && self.lean_outputs_home() > 0;
            }
            if has(READS) {
                changed |= self.lean_reassociate_aligned_add_or();
                changed |= self.lean_coalesce_raw_loads(CONFIG.wide_shifted_loads);
            }
            if has(WAVES) {
                changed |= self.lean_fold_uniform_wave_reads();
            }
            if !changed {
                break;
            }
        }
        // (Not on an AMD card, where reads at one place for all lanes are cheap beside one at a place of each lane's own. Not measured.)
        if has(READS) && crate::emit::radeon().is_none() && crate::emit::rows_once() && self.lean_read_one_row() {
            self.lean_drop_dead();
            self.lean_merge(passes, CONFIG);
        }
        if has(WAVES) && self.no_helper_lanes && self.lean_fold_exec_masks() {
            self.lean_prune();
            self.lean_merge_linear_blocks();
        }
        if has(REPEATED_TESTS) && self.lean_fuse_same_cond_diamonds() {
            self.lean_merge_linear_blocks();
            self.lean_merge(passes, CONFIG);
        }
        self.lean_share_sides(passes, CONFIG);
        if has(GUARDED) {
            self.lean_drop_dead();
            let mut any = false;
            for _ in 0..3 {
                if !self.lean_remove_guarded_selects() {
                    break;
                }
                any = true;
            }
            if any && passes != DEAD {
                self.lean_merge(passes, CONFIG);
            }
        }
        if has(VALUES) {
            self.lean_fold_simple_diamonds();
            self.lean_retype_float_joins();
            self.lean_fold_scaled_integer_guards();
            self.lean_merge_linear_blocks();
        }
        if has(READS) {
            self.lean_reassociate_aligned_add_or();
            self.lean_coalesce_raw_loads(CONFIG.wide_shifted_loads);
            self.lean_coalesce_raw_reads();
            self.lean_reuse_material_reads();
            self.lean_share_view_shift_bounds();
            self.lean_merge(REUSE | FIXED, CONFIG);
            self.lean_forward_raw_lanes();
            self.lean_drop_dead();
            self.lean_narrow_raw_loads();
        }
        self.lean_drop_dead();
        self.fast_fp = fast_fp;
        // (AMD's driver can take the wrong side of a branch on a negated condition: `optimise_for`. A tree of selects leaves such ones.)
        if self.branch_on_plain_conditions() {
            self.lean_drop_dead();
        }
    }
}
