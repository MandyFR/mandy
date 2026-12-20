//! The switches of the clean-up passes over a finished module (`bitcode::opt`) and what they ask
//! of the host. Each switch is an environment variable read once (`0`, `off`, `false` or `no`:
//! off; `1`, `on`, `true` or `yes`: on; anything else: its default) and one of the translator's
//! switches ([`crate::SWITCHES`]), so part of the key of every kept translation.
//!
//! Passes are exact (the module computes the same values for every input) unless the switch says
//! otherwise; `docs/shader_passes.md` lists the others with what they suppose.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// `Some` for `1`, `on`, `true` or `yes`, and for `0`, `off`, `false` or `no`.
fn switch_word(value: Option<&str>) -> Option<bool> {
    match value?.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// Declares a switch: its function, the function that runs a closure with it set on this thread
/// (tests compare both ways), its variable and its default.
macro_rules! switch {
    ($(#[$doc:meta])* $name:ident, $with:ident, $var:literal, $default:expr) => {
        $(#[$doc])*
        pub(crate) fn $name() -> bool {
            switches::$name.get().unwrap_or_else(|| {
                static ON: OnceLock<bool> = OnceLock::new();
                *ON.get_or_init(|| switch_word(std::env::var($var).ok().as_deref()).unwrap_or($default))
            })
        }

        /// Runs `f` with the switch set to `on` on this thread.
        #[allow(dead_code)]
        pub(crate) fn $with<R>(on: bool, f: impl FnOnce() -> R) -> R {
            crate::ir::scoped(&switches::$name, Some(on), f)
        }
    };
}

#[allow(non_upper_case_globals)]
mod switches {
    use super::Cell;
    macro_rules! cells {
        ($($name:ident)*) => { thread_local! { $(pub(super) static $name: Cell<Option<bool>> = const { Cell::new(None) };)* } };
    }
    cells! {
        bounded_loops_enabled flm3_enabled flm_fmad_enabled legacy_mul_zero_sign_enabled sink_lca shader_d2
        mesh_workgroup_fold_enabled mesh_workgroup_fold_v2_enabled mesh_fold_dyn_enabled native_f16_asked
        native_f16_ext_enabled demand_sink_enabled uniform_viewid_enabled pressure_hoist_enabled
        pressure_v2_enabled f16_intrinsic joined_scans
    }
}

switch!(
    /// `LEONIDA_BOUNDED_LOOPS`: the iteration guard of a loop proved to end is left out.
    bounded_loops_enabled, with_bounded_loops, "LEONIDA_BOUNDED_LOOPS", true
);
switch!(
    /// `LEONIDA_FLM3`: not exact. The zero test of the console's legacy multiply (`0 * x = 0`) is
    /// left out where no infinity or NaN is seen to reach it, with inputs, constants, textures and
    /// buffers supposed finite; the programs of `by_hash::sound_legacy_muls` keep it unless bounds
    /// prove it useless. Off by default since 2.1.3: speckled dark asphalt under headlights
    /// appeared with it in 2.1.0; `1` turns it on.
    flm3_enabled, with_flm3, "LEONIDA_FLM3", false
);
switch!(
    /// `LEONIDA_FLM_FMAD`: the bounds of [`with_sound_legacy_muls`] for every program.
    flm_fmad_enabled, with_flm_fmad, "LEONIDA_FLM_FMAD", false
);
switch!(
    /// `LEONIDA_LEGACY_MUL_ZERO_SIGN`: a legacy multiply keeps +0 for a zero factor of either
    /// sign: a plain product only for two factors that are never zero.
    legacy_mul_zero_sign_enabled, with_legacy_mul_zero_sign, "LEONIDA_LEGACY_MUL_ZERO_SIGN", false
);
switch!(
    /// `LEONIDA_SHADER_SINK_LCA`: a value is made in the block that dominates its uses, not above.
    sink_lca, with_sink_lca, "LEONIDA_SHADER_SINK_LCA", true
);
switch!(
    /// `LEONIDA_SHADER_D2`: the passes of `bitcode::d2` (barriers, bounds of group memory, waves
    /// cut in two, descriptors out of loops).
    shader_d2, with_shader_d2, "LEONIDA_SHADER_D2", true
);
switch!(
    /// `LEONIDA_MESH_FOLD`: on a host of 32-lane waves, a mesh program of 64 to 128 threads whose
    /// lanes never meet runs as one wave that loops.
    mesh_workgroup_fold_enabled, with_mesh_workgroup_fold, "LEONIDA_MESH_FOLD", true
);
switch!(
    /// `LEONIDA_MESH_FOLD_V2`: what every turn of that loop reads alike is read before it.
    mesh_workgroup_fold_v2_enabled, with_mesh_workgroup_fold_v2, "LEONIDA_MESH_FOLD_V2", true
);
switch!(
    /// `LEONIDA_MESH_FOLD_DYN`: that loop turns only as often as the exported counts ask.
    mesh_fold_dyn_enabled, with_mesh_fold_dyn, "LEONIDA_MESH_FOLD_DYN", true
);
switch!(
    /// `LEONIDA_NATIVE_F16`: 16-bit additions and products are the card's own where it has them.
    native_f16_asked, with_native_f16, "LEONIDA_NATIVE_F16", true
);
switch!(
    /// `LEONIDA_NATIVE_F16_EXT`: so are fused multiply-adds, and joins of 16-bit values keep them
    /// 16 bits wide.
    native_f16_ext_enabled, with_native_f16_ext, "LEONIDA_NATIVE_F16_EXT", true
);
switch!(
    /// `LEONIDA_DEMAND_SINK`: loads only one way out of a block reads are made on that way.
    demand_sink_enabled, with_demand_sink, "LEONIDA_DEMAND_SINK", false
);
switch!(
    /// `LEONIDA_UNIFORM_VIEWID`: more values known alike in a wave, and the exact table of which
    /// inputs each output depends on.
    uniform_viewid_enabled, with_uniform_viewid, "LEONIDA_UNIFORM_VIEWID", false
);
switch!(
    /// `LEONIDA_PRESSURE_HOIST`: what leaves a loop is bounded by the registers it would hold.
    pressure_hoist_enabled, with_pressure_hoist, "LEONIDA_PRESSURE_HOIST", true
);
switch!(
    /// `LEONIDA_PRESSURE_V2`: the same, with the peak of the whole program counted.
    pressure_v2_enabled, with_pressure_v2, "LEONIDA_PRESSURE_V2", true
);
switch!(
    /// `LEONIDA_F16_INTRINSIC`: a 32-bit value narrowed to 16 bits and widened again is folded.
    f16_intrinsic, with_f16_intrinsic, "LEONIDA_F16_INTRINSIC", false
);
switch!(
    /// `LEONIDA_JOINED_SCANS`: a compute loop each lane leaves on its own meets its iteration
    /// limit in its one exit, the wave sums and prefixes after such a loop go through group
    /// memory, and group memory addresses made from the group's number stay in bounds
    /// (`lower::guard_exits`, `lower::scan_blocks`, `lower::group_derived`).
    joined_scans, with_joined_scans, "LEONIDA_JOINED_SCANS", true
);

/// The variables of this module, for [`crate::SWITCHES`].
#[cfg(test)]
pub(crate) const NAMES: [&str; 17] = [
    "LEONIDA_BOUNDED_LOOPS",
    "LEONIDA_FLM3",
    "LEONIDA_FLM_FMAD",
    "LEONIDA_LEGACY_MUL_ZERO_SIGN",
    "LEONIDA_SHADER_SINK_LCA",
    "LEONIDA_SHADER_D2",
    "LEONIDA_MESH_FOLD",
    "LEONIDA_MESH_FOLD_V2",
    "LEONIDA_MESH_FOLD_DYN",
    "LEONIDA_NATIVE_F16",
    "LEONIDA_NATIVE_F16_EXT",
    "LEONIDA_DEMAND_SINK",
    "LEONIDA_UNIFORM_VIEWID",
    "LEONIDA_PRESSURE_HOIST",
    "LEONIDA_PRESSURE_V2",
    "LEONIDA_F16_INTRINSIC",
    "LEONIDA_JOINED_SCANS",
];

/// Runs `f` with legacy multiplies translated soundly when `on`: zero tests left out only over
/// operands bounded away from overflow, and +0 kept for a zero factor of either sign.
pub(crate) fn with_sound_legacy_muls<R>(on: bool, f: impl FnOnce() -> R) -> R {
    if on { with_flm_fmad(true, || with_legacy_mul_zero_sign(true, f)) } else { f() }
}

/// Whether the host has native 16-bit shader operations (`D3D12_OPTIONS4`): 0 not said (a tool
/// without a host: none), 1 yes, 2 no.
static HOST_NATIVE_16BIT: AtomicU8 = AtomicU8::new(0);

/// Says whether the host has native 16-bit shader operations.
pub fn set_host_native_16bit(on: bool) {
    HOST_NATIVE_16BIT.store(if on { 1 } else { 2 }, Ordering::Relaxed);
}

/// Whether the host said it has native 16-bit shader operations ([`set_host_native_16bit`]).
pub fn host_native_16bit() -> bool {
    HOST_NATIVE_16BIT.load(Ordering::Relaxed) == 1
}

/// [`flm3_enabled`] for the program being emitted: off where `LEONIDA_INEXACT_HASHES` leaves it
/// exact (`super::inexact`).
pub(crate) fn flm3() -> bool {
    flm3_enabled() && !super::inexact::exact_now()
}

/// [`joined_scans`] for the program being emitted: off where `LEONIDA_INEXACT_HASHES` leaves it
/// exact (`super::inexact`).
pub(crate) fn joined_scans_on() -> bool {
    joined_scans() && !super::inexact::exact_now()
}

/// Whether 16-bit additions and products are the card's own in the program being emitted (never
/// where `LEONIDA_INEXACT_HASHES` leaves it exact: `super::inexact`).
pub(crate) fn native_f16() -> bool {
    use super::tune::{NativeF16Mode, current_tune};
    !super::inexact::exact_now()
        && native_f16_asked()
        && host_native_16bit()
        && current_tune().and_then(|t| t.native_f16) != Some(NativeF16Mode::Off)
}

/// Whether fused multiply-adds and joins of 16-bit values are the card's own (never where
/// `LEONIDA_INEXACT_HASHES` leaves the program exact: `super::inexact`).
pub(crate) fn native_f16_ext_on() -> bool {
    use super::tune::{NativeF16Mode, current_tune};
    if super::inexact::exact_now() {
        return false;
    }
    match current_tune().and_then(|t| t.native_f16) {
        Some(NativeF16Mode::ExpandedFma) => true,
        Some(NativeF16Mode::Off | NativeF16Mode::Basic6) => false,
        None => native_f16_ext_enabled(),
    }
}

/// Whether the loop of a folded mesh program turns only as often as its counts ask.
pub(crate) fn mesh_fold_dyn() -> bool {
    use super::tune::{MeshFoldMode, current_tune};
    match current_tune().and_then(|t| t.mesh_fold) {
        Some(MeshFoldMode::V1DynTrip | MeshFoldMode::V2UniformHoist) => true,
        Some(MeshFoldMode::Off | MeshFoldMode::V1) => false,
        None => mesh_fold_dyn_enabled(),
    }
}

/// Whether loads sink to the one way out that reads them in the program being emitted.
pub(crate) fn demand_sink_exit_loads_on() -> bool {
    use super::tune::{DemandSinkMode, current_tune};
    match current_tune().and_then(|t| t.demand_sink) {
        Some(DemandSinkMode::ExitLoadsOnly) => true,
        Some(DemandSinkMode::Off) => false,
        None => demand_sink_enabled(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_switch_is_part_of_the_translations_key() {
        for name in super::NAMES {
            assert!(crate::SWITCHES.contains(&name), "{name}");
        }
    }
}
