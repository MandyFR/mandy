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
pub(super) fn switch_word(value: Option<&str>) -> Option<bool> {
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
        bounded_loops_enabled flm_fmad_enabled legacy_mul_zero_sign_enabled sink_lca shader_d2
        mesh_workgroup_fold_enabled mesh_workgroup_fold_v2_enabled mesh_fold_dyn_enabled native_f16_asked
        native_f16_ext_enabled demand_sink_enabled uniform_viewid_enabled pressure_hoist_enabled
        pressure_v2_enabled f16_intrinsic joined_scans work_gates wave_scans depth16_steps
        layer_gradients even_waits store_waits halves_meet
    }
}

switch!(
    /// `LEONIDA_BOUNDED_LOOPS`: the iteration guard of a loop proved to end is left out.
    bounded_loops_enabled, with_bounded_loops, "LEONIDA_BOUNDED_LOOPS", true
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
switch!(
    /// `LEONIDA_WORK_GATES`: work for one side of a select goes behind a branch the wave takes together.
    /// Unset: on NVIDIA's cards, whose driver took every program of the corpus it changes.
    work_gates, with_work_gates, "LEONIDA_WORK_GATES", super::host_nvidia()
);
switch!(
    /// `LEONIDA_WAVE_SCANS`: the sums [`joined_scans`] sends through group memory are the wave's own
    /// operations behind a wait of the whole group, which brings a wave's lanes together again.
    /// Unset: on NVIDIA's cards, where that was measured and checked.
    wave_scans, with_wave_scans, "LEONIDA_WAVE_SCANS", super::host_nvidia()
);
switch!(
    /// `LEONIDA_DEPTH16_STEPS`: a whole number the title reads back from a 16-bit depth comes back
    /// from the 24 bits that stand in for it (`lower::depth_steps`).
    depth16_steps, with_depth16_steps, "LEONIDA_DEPTH16_STEPS", true
);
switch!(
    /// `LEONIDA_LAYER_GRADIENTS`: a texture read behind a branch only some pixels of a quad take is
    /// read by gradients made where the quad is whole (`bitcode::opt::quad_gradients`).
    /// Unset: on NVIDIA's cards, which alone read the finest level there.
    layer_gradients, with_layer_gradients, "LEONIDA_LAYER_GRADIENTS", super::host_nvidia()
);
switch!(
    /// `LEONIDA_EVEN_WAITS`: every wave of a thread group passes as many group waits, whichever way
    /// it takes (`bitcode::even_waits`).
    even_waits, with_even_waits, "LEONIDA_EVEN_WAITS", true
);
switch!(
    /// `LEONIDA_STORE_WAITS`: a wait for stores the console's compiler left without its group's
    /// barrier stays a barrier of the views (`lower::store_waits`).
    store_waits, with_store_waits, "LEONIDA_STORE_WAITS", true
);
switch!(
    /// `LEONIDA_HALVES_MEET`: what one half of a console wave writes and the other reads is kept in
    /// the console's order in the programs that say nothing of it (`by_hash::HALVES_MEET`,
    /// `by_hash::GROUP_FENCES`).
    halves_meet, with_halves_meet, "LEONIDA_HALVES_MEET", true
);

/// What the translation supposes of the console's 32-bit floats: `LEONIDA_FAST_MATH`, and
/// `LEONIDA_FLM3` as it was before that one. Not exact but for [`FastMath::Exact`]:
/// `docs/shader_passes.md` says what each supposes and what it can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastMath {
    /// Nothing: the console's legacy multiply keeps its zero test (`0 * x = 0`) but where the
    /// factors prove it useless ([`super::lmul`]).
    Exact,
    /// The zero test goes where no infinity or NaN is seen to reach the multiply, with inputs,
    /// constants, textures and buffers supposed finite.
    Flm3,
    /// [`FastMath::Flm3`], but what is read from memory (textures, buffers, group memory) may be an
    /// infinity or a NaN: the zero test stays wherever such a value reaches the multiply, so none
    /// that was once stored spreads by a weight of 0. Inputs and what constant buffer views
    /// read are supposed finite.
    Stored,
    /// The host's own arithmetic (`bitcode/opt/fast_math.rs`): the zero test goes where neither
    /// factor comes right from an operation that makes an infinity, sums and products may be
    /// reordered and fused, and maxima, minima, medians, sines and the narrowing to 16 bits are
    /// the card's instructions as they come; but for what the position, the depth and the tests
    /// for an infinity or a NaN are computed from.
    Full,
}

/// The mode with neither switch set: [`FastMath::Full`] on NVIDIA's cards, the ones it was played
/// on; [`FastMath::Flm3`] on the others that may trust what memory holds ([`fast_math_card`]);
/// [`FastMath::Exact`] on the rest, for as long as nobody whose card showed the points that took
/// `flm3` off them has looked at [`FastMath::Stored`].
fn card_default(trusts_memory: bool, nvidia: bool) -> FastMath {
    match (trusts_memory, nvidia) {
        (false, _) => FastMath::Exact,
        (true, true) => FastMath::Full,
        (true, false) => FastMath::Flm3,
    }
}

/// Whether the host card takes the fast maths that suppose memory finite by default: NVIDIA's,
/// Intel's and the Radeon RX 9000; not the other Radeons, where an infinity or a NaN spreads
/// through the indirect lighting.
pub fn fast_math_card() -> bool {
    // amd-only: begin
    if super::amd::host_amd() && !super::amd::host_rx_9000() {
        return false;
    }
    // amd-only: end
    true
}

/// The mode the switches ask for: `LEONIDA_FAST_MATH` (`flm3`, `stored`, `full`, or an off word or
/// `exact`), else `LEONIDA_FLM3` (on or off), else `None`.
fn fast_math_asked(mode: Option<&str>, flm3: Option<&str>) -> Option<FastMath> {
    let word = mode.map(|v| v.trim().to_ascii_lowercase());
    match word.as_deref() {
        Some("flm3") => return Some(FastMath::Flm3),
        Some("stored") => return Some(FastMath::Stored),
        Some("full") => return Some(FastMath::Full),
        Some("exact") => return Some(FastMath::Exact),
        Some(w) if switch_word(Some(w)) == Some(false) => return Some(FastMath::Exact),
        _ => {}
    }
    switch_word(flm3).map(|on| if on { FastMath::Flm3 } else { FastMath::Exact })
}

thread_local! {
    /// The mode [`with_fast_math`] set on this thread.
    static FAST_MATH: Cell<Option<FastMath>> = const { Cell::new(None) };
}

/// The mode the program being translated takes: what the switches ask for, else the card's
/// ([`fast_math_card`]). The host is asked at each call (it is known before the first
/// translation, not before the first question). The unit tests of this crate compare exact forms:
/// exact there, but where one asks for a mode.
pub fn fast_math() -> FastMath {
    if let Some(mode) = FAST_MATH.get() {
        return mode;
    }
    static ASKED: OnceLock<Option<FastMath>> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let var = |name| std::env::var(name).ok();
        fast_math_asked(var("LEONIDA_FAST_MATH").as_deref(), var("LEONIDA_FLM3").as_deref())
    });
    asked.unwrap_or_else(|| {
        if cfg!(test) { FastMath::Exact } else { card_default(fast_math_card(), super::host_nvidia()) }
    })
}

/// Runs `f` with the translations of this thread in `mode`.
pub fn with_fast_math<R>(mode: FastMath, f: impl FnOnce() -> R) -> R {
    crate::ir::scoped(&FAST_MATH, Some(mode), f)
}

/// Whether the zero test of the legacy multiply goes where nothing not finite is seen to reach
/// it ([`FastMath::Flm3`], [`FastMath::Stored`]); the programs of `by_hash::sound_legacy_muls` keep
/// it unless bounds prove it useless.
pub(crate) fn flm3_enabled() -> bool {
    matches!(fast_math(), FastMath::Flm3 | FastMath::Stored)
}

/// Whether a value read from memory may be an infinity or a NaN ([`FastMath::Stored`]).
pub(crate) fn doubts_memory() -> bool {
    fast_math() == FastMath::Stored
}

/// Whether the program being translated takes the host's own arithmetic ([`FastMath::Full`]).
pub(crate) fn full_fast_math() -> bool {
    fast_math() == FastMath::Full
}

/// The variables of this module, for [`crate::SWITCHES`].
#[cfg(test)]
pub(crate) const NAMES: [&str; 25] = [
    "LEONIDA_BOUNDED_LOOPS",
    "LEONIDA_FAST_MATH",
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
    "LEONIDA_WORK_GATES",
    "LEONIDA_WAVE_SCANS",
    "LEONIDA_DEPTH16_STEPS",
    "LEONIDA_LAYER_GRADIENTS",
    "LEONIDA_EVEN_WAITS",
    "LEONIDA_STORE_WAITS",
    "LEONIDA_HALVES_MEET",
];

/// Runs `f` with legacy multiplies translated soundly when `on`: zero tests left out only over
/// operands bounded away from overflow, and +0 kept for a zero factor of either sign. None of
/// [`FastMath::Full`] in such a program: its infinities are values it computes with.
pub(crate) fn with_sound_legacy_muls<R>(on: bool, f: impl FnOnce() -> R) -> R {
    if !on {
        return f();
    }
    let sound = || with_flm_fmad(true, || with_legacy_mul_zero_sign(true, f));
    if full_fast_math() { with_fast_math(FastMath::Flm3, sound) } else { sound() }
}

/// Runs `f` without [`FastMath::Full`] when `on`: as [`FastMath::Flm3`] instead
/// (`by_hash::own_rounding`).
pub(crate) fn with_own_rounding<R>(on: bool, f: impl FnOnce() -> R) -> R {
    if on && full_fast_math() { with_fast_math(FastMath::Flm3, f) } else { f() }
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

/// Whether 16-bit additions and products are the card's own in the program being emitted.
pub(crate) fn native_f16() -> bool {
    use super::tune::{NativeF16Mode, current_tune};
    native_f16_asked()
        && host_native_16bit()
        && current_tune().and_then(|t| t.native_f16) != Some(NativeF16Mode::Off)
}

/// Whether fused multiply-adds and joins of 16-bit values are the card's own.
pub(crate) fn native_f16_ext_on() -> bool {
    use super::tune::{NativeF16Mode, current_tune};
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
    /// Full fast maths on NVIDIA's cards alone; none on a card that may not trust its memory.
    #[test]
    fn full_fast_maths_are_the_default_of_nvidias_cards_alone() {
        use super::{FastMath, card_default};
        assert_eq!(card_default(true, true), FastMath::Full);
        assert_eq!(card_default(true, false), FastMath::Flm3);
        assert_eq!(card_default(false, false), FastMath::Exact);
        assert_eq!(card_default(false, true), FastMath::Exact);
    }

    #[test]
    fn every_switch_is_part_of_the_translations_key() {
        for name in super::NAMES {
            assert!(crate::SWITCHES.contains(&name), "{name}");
        }
    }

    #[test]
    fn the_fast_math_switches_read_as_documented() {
        use super::FastMath::{Exact, Flm3, Full, Stored};
        for (mode, flm3, want) in [
            (None, None, None),
            (Some("flm3"), None, Some(Flm3)),
            (Some(" FLM3 "), Some("0"), Some(Flm3)),
            (Some("stored"), Some("0"), Some(Stored)),
            (Some("full"), None, Some(Full)),
            (Some(" Full"), Some("1"), Some(Full)),
            (Some("0"), Some("1"), Some(Exact)),
            (Some("off"), None, Some(Exact)),
            (Some("exact"), None, Some(Exact)),
            // No mode: as unset, so `LEONIDA_FLM3` says.
            (Some("maybe"), None, None),
            (Some(""), Some("0"), Some(Exact)),
            (None, Some("1"), Some(Flm3)),
            (None, Some("on"), Some(Flm3)),
            (None, Some("0"), Some(Exact)),
            (None, Some("maybe"), None),
        ] {
            assert_eq!(super::fast_math_asked(mode, flm3), want, "{mode:?}, {flm3:?}");
        }
    }

    // amd-only: begin
    /// NVIDIA's and Intel's cards and the Radeon RX 9000 trust what memory holds; the other Radeons
    /// do not.
    #[test]
    fn a_radeon_before_the_rx_9000_does_not_trust_memory() {
        use crate::emit::amd::{TEST_HOST_AMD, TEST_HOST_RX_9000};
        for (amd, rx_9000, want) in [(false, false, true), (true, false, false), (true, true, true)] {
            TEST_HOST_AMD.set(Some(amd));
            TEST_HOST_RX_9000.set(Some(rx_9000));
            assert_eq!(super::fast_math_card(), want, "AMD {amd}, RX 9000 {rx_9000}");
        }
        TEST_HOST_AMD.set(None);
        TEST_HOST_RX_9000.set(None);
    }
    // amd-only: end

    #[test]
    fn a_mode_set_on_a_thread_ends_with_its_closure() {
        use super::{FastMath, fast_math, with_fast_math};
        let before = fast_math();
        with_fast_math(FastMath::Flm3, || {
            assert!(super::flm3_enabled());
            with_fast_math(FastMath::Exact, || assert!(!super::flm3_enabled()));
            assert_eq!(fast_math(), FastMath::Flm3);
        });
        assert_eq!(fast_math(), before);
    }

    /// The programs that compute with infinities keep the sound products of `flm3` in `full`, and
    /// exact ones in `0`.
    #[test]
    fn a_program_of_sound_products_takes_no_full_fast_maths() {
        use super::{FastMath, fast_math, with_fast_math, with_sound_legacy_muls};
        for (mode, want) in [
            (FastMath::Full, FastMath::Flm3),
            (FastMath::Flm3, FastMath::Flm3),
            (FastMath::Stored, FastMath::Stored),
            (FastMath::Exact, FastMath::Exact),
        ] {
            with_fast_math(mode, || {
                with_sound_legacy_muls(true, || {
                    assert_eq!(fast_math(), want, "{mode:?}");
                    assert!(super::flm_fmad_enabled() && super::legacy_mul_zero_sign_enabled());
                });
                with_sound_legacy_muls(false, || assert_eq!(fast_math(), mode));
                super::with_own_rounding(true, || {
                    assert_eq!(fast_math(), want, "{mode:?}");
                    assert!(!super::flm_fmad_enabled());
                });
                super::with_own_rounding(false, || assert_eq!(fast_math(), mode));
            });
        }
    }
}
