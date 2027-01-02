//! Xbox Series shaders to host shaders.
//!
//! An Xbox Series shader is a standard DXBC container ([`dxbc`]). Its `DXIL`
//! part ([`dxil`]) may carry Xbox additions around the LLVM bitcode: an
//! `XDAT` table before it indexing blobs after it, among them `xbop`
//! (compiler options) and the zlib-compressed GFX10 code. The bitcode may use
//! console-only intrinsics, so the GFX10 code is translated in general.

pub mod bvh;
pub(crate) mod det;
pub mod dxbc;
pub mod dxil;
pub mod emit;
pub mod gfx10;
pub mod io;
pub mod ir;
pub mod native;
pub mod resource;
pub mod spill;
pub mod structure;

pub use dxbc::{Container, FourCC, Part};
pub use dxil::{DxilProgram, ShaderKind, XboxExtras};
pub use native::{
    HwStage, NativeProgram, ResourceType, RootParam, RootType, UsedResource, native_programs,
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShaderError {
    #[error("not a DXBC container")]
    NotDxbc,
    #[error("malformed shader: {0}")]
    Malformed(&'static str),
    #[error("GFX10 code at {offset:#x}: {reason}")]
    Isa { offset: usize, reason: &'static str },
    /// Valid code the translator cannot handle yet: an opcode name or a construct.
    #[error("GFX10 code at {offset:#x}: {what} is not supported")]
    Unsupported { offset: usize, what: &'static str },
}

/// Subsystem sources included per-program via [`emit::rules_for`] rather than
/// hashing them into every shader's global key (`emit/rayquery.rs` and
/// `emit/sites/derive.rs` for inline ray-query sites, `emit/alike.rs` for
/// `by_hash::ALIKE`, `emit/own_bits.rs` for wave64 CS > 32 threads on wave32
/// hosts, `emit/bitcode/pairs.rs` for `Rule::LanePairs`, `emit/intersect.rs`
/// for BVH ray-intersection opcodes, `emit/lower/perm.rs` for `v_perm_b32` /
/// `v_movrel*`, and `emit/counted.rs` for shaders with backward branches).
pub(crate) const SCOPED_ALIKE: &str = include_str!("emit/alike.rs");
pub(crate) const SCOPED_OWN_BITS: &str = include_str!("emit/own_bits.rs");
pub(crate) const SCOPED_RAYQUERY: &str = include_str!("emit/rayquery.rs");
pub(crate) const SCOPED_SITES_DERIVE: &str = include_str!("emit/sites/derive.rs");
pub(crate) const SCOPED_PAIRS: &str = include_str!("emit/bitcode/pairs.rs");
pub(crate) const SCOPED_INTERSECT: &str = include_str!("emit/intersect.rs");
pub(crate) const SCOPED_PERM: &str = include_str!("emit/lower/perm.rs");
pub(crate) const SCOPED_COUNTED: &str = include_str!("emit/counted.rs");

/// The translator's core sources, by which translations kept on disk tell
/// whether this translator made them (`leonida-gpu` `shader_cache`): a
/// rebuild that changed no file here keeps them (the fork leonida-amd,
/// 4436f8f1).
///
/// Excluded here (all verified in `tests/sources.rs`):
/// - Data files of rules by hash (`emit/by_hash/*.rs`, `emit/sites/table.rs`,
///   `emit/sites/table/*.rs`):
///   keyed per program via [`emit::rules_for`].
/// - Scoped subsystem implementations ([`scoped_sources`]): keyed per matching
///   program inside [`emit::rules_for`].
/// - Auxiliary/test/non-translator sources ([`aux_sources`]): never executed
///   by [`emit::translate`] or [`emit::translate_quad_masked`].
// amd-only: begin
pub fn sources() -> &'static [&'static str] {
    emit::amd::key_sources(all_sources())
}

/// The translator's core sources as they are on disk, AMD forms included ([`sources`] gives
/// the text the translation cache's key takes of them, `emit::amd::key_sources`).
pub fn all_sources() -> &'static [&'static str] {
// amd-only: end
// amd-key: pub fn sources() -> &'static [&'static str] {
    &[
        include_str!("bvh.rs"),
        include_str!("det.rs"),
        include_str!("dxbc.rs"),
        include_str!("dxil.rs"),
        // amd-only: begin
        include_str!("emit/amd.rs"),
        // amd-only: end
        include_str!("emit/bitcode.rs"),
        include_str!("emit/bitcode/groups.rs"),
        include_str!("emit/bitcode/opt.rs"),
        include_str!("emit/bitcode/d2.rs"),
        include_str!("emit/bitcode/even_waits.rs"),
        include_str!("emit/bitcode/mesh_fold.rs"),
        include_str!("emit/bitcode/opt/bitcode_passes.rs"),
        include_str!("emit/bitcode/opt/bounded_loops.rs"),
        include_str!("emit/bitcode/opt/fast_math.rs"),
        include_str!("emit/bitcode/opt/flm3.rs"),
        include_str!("emit/bitcode/opt/flm_bounds.rs"),
        include_str!("emit/bitcode/opt/gates.rs"),
        include_str!("emit/bitcode/opt/gfx_flow.rs"),
        include_str!("emit/bitcode/opt/guarded_facts.rs"),
        include_str!("emit/bitcode/opt/mesh_fold_v2.rs"),
        include_str!("emit/bitcode/opt/pressure.rs"),
        include_str!("emit/bitcode/opt/quad_gradients.rs"),
        // amd-only: begin
        include_str!("emit/bitcode/opt/shared_values.rs"),
        include_str!("emit/bitcode/opt/shared_values/check.rs"),
        // amd-only: end
        include_str!("emit/bitcode/opt/trial.rs"),
        include_str!("emit/bitcode/pass.rs"),
        include_str!("emit/bitcode/reuse.rs"),
        include_str!("emit/bitcode/uniform_analysis.rs"),
        include_str!("emit/bitcode/uniformity.rs"),
        include_str!("emit/bitcode/verify.rs"),
        include_str!("emit/by_hash.rs"),
        include_str!("emit/container.rs"),
        include_str!("emit/depth_steps.rs"),
        include_str!("emit/float_counts.rs"),
        include_str!("emit/halves.rs"),
        include_str!("emit/hpairs.rs"),
        include_str!("emit/lmul.rs"),
        include_str!("emit/lower.rs"),
        include_str!("emit/made.rs"),
        include_str!("emit/meshcounts.rs"),
        include_str!("emit/meshexact.rs"),
        include_str!("emit/mod.rs"),
        include_str!("emit/passes.rs"),
        include_str!("emit/point_round.rs"),
        include_str!("emit/reflect.rs"),
        include_str!("emit/sampler.rs"),
        include_str!("emit/shader.rs"),
        include_str!("emit/sites.rs"),
        include_str!("emit/sites/local.rs"),
        include_str!("emit/store_waits.rs"),
        include_str!("emit/threading.rs"),
        include_str!("emit/tune.rs"),
        include_str!("emit/vignette.rs"),
        include_str!("emit/wave.rs"),
        include_str!("gfx10/fields.rs"),
        include_str!("gfx10/mod.rs"),
        include_str!("gfx10/opcodes.rs"),
        include_str!("gfx10/sp3.rs"),
        include_str!("io.rs"),
        include_str!("ir.rs"),
        include_str!("lib.rs"),
        include_str!("native.rs"),
        include_str!("resource.rs"),
        include_str!("spill.rs"),
        include_str!("structure.rs"),
    ]
}

/// Optional translation subsystems hashed per-program in [`emit::rules_for`]
/// rather than globally in [`sources`].
pub fn scoped_sources() -> &'static [&'static str] {
    &[
        SCOPED_ALIKE,
        SCOPED_OWN_BITS,
        SCOPED_RAYQUERY,
        SCOPED_SITES_DERIVE,
        SCOPED_PAIRS,
        SCOPED_INTERSECT,
        SCOPED_PERM,
        SCOPED_COUNTED,
        // option-only: begin
        include_str!("emit/bounded_positions.rs"),
        include_str!("emit/class_bits.rs"),
        include_str!("emit/folded_groups.rs"),
        include_str!("emit/halved_products.rs"),
        include_str!("emit/lifted_limits.rs"),
        include_str!("emit/postfx.rs"),
        RAW_REFLECTIONS[0],
        RAW_REFLECTIONS[1],
        RAW_REFLECTIONS[2],
        emit::amd::NESTS,
        emit::amd::JOINED_ADDS,
        // option-only: end
    ]
}
// option-only: begin

/// The reflections' second translation (`emit::raw_reflections`), in the key of the programs it is
/// asked for alone.
pub(crate) const RAW_REFLECTIONS: [&str; 3] = [
    include_str!("emit/raw_reflections.rs"),
    include_str!("emit/lower/raw_reflections.rs"),
    include_str!("emit/bitcode/opt/pixel_places.rs"),
];
// option-only: end

/// Crate source files outside shader translation (`emit::translate` /
/// `emit::translate_quad_masked`): offline tests, host D3D12 test runner,
/// DXIL validator wrapper, the synthetic geometry shader `rect_list_gs`, and
/// files compiled by tests only (`ir/tests.rs`, `emit/bitcode/line.rs`).
pub fn aux_sources() -> &'static [&'static str] {
    &[
        include_str!("emit/bitcode/line.rs"),
        include_str!("emit/bitcode/opt/own_tests.rs"),
        // amd-only: begin
        include_str!("emit/bitcode/opt/shared_values/tests.rs"),
        // amd-only: end
        include_str!("emit/buffer_tests.rs"),
        include_str!("emit/host.rs"),
        include_str!("emit/hpairs_tests.rs"),
        // option-only: begin
        include_str!("emit/lower/joined_adds_tests.rs"),
        // option-only: end
        // amd-only: begin
        include_str!("emit/quad_kill_tests.rs"),
        // amd-only: end
        include_str!("emit/rect.rs"),
        include_str!("emit/validator.rs"),
        include_str!("ir/tests.rs"),
    ]
}

/// The switches the translation of a shader reads (`LEONIDA_...`): part of
/// what a kept translation was made with, each as [`switch_key`] takes it.
pub const SWITCHES: &[&str] = &[
    "LEONIDA_LOOP_REPORT",
    "LEONIDA_MESH_EDGE_FLAGS",
    "LEONIDA_MESH_EXACT",
    "LEONIDA_SHADER_LOOP_LIMIT",
    "LEONIDA_SHADER_OPT",
    "LEONIDA_CONSTANTS_CBV",
    "LEONIDA_ROOT_TABLES_DRAWS",
    "LEONIDA_NAMED_CONSTANTS",
    "LEONIDA_LEGACY_MUL",
    "LEONIDA_PINGPONG_EXCHANGE",
    "LEONIDA_HALF_PAIRS",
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
    "LEONIDA_LICM_CBUF",
    // `emit::sites::host_ray_queries`: listed walks stay software walks.
    "LEONIDA_SOFTWARE_RT",
];

/// What a kept translation's key takes of switch `name` (one of [`SWITCHES`]) set to `value`, on a
/// host where the 16-bit pairs are on by default or not (`half_pairs_on`: `emit::hpairs::default_on`):
/// the value as it is set, but for `LEONIDA_HALF_PAIRS` the level it gives there (`emit::hpairs`),
/// so the values that give one level share their translations; and nothing for `LEONIDA_FAST_MATH`
/// and `LEONIDA_FLM3`, whose mode on the host ([`emit::fast_math`]) the key takes by itself.
pub fn switch_key(name: &str, value: Option<&std::ffi::OsStr>, half_pairs_on: bool) -> Option<Vec<u8>> {
    if name == "LEONIDA_HALF_PAIRS" {
        // (a value that is no UTF-8 reads as unset, as `std::env::var` gives a run none)
        let level = emit::hpairs::level_of(value.and_then(|v| v.to_str()), half_pairs_on);
        return Some(format!("{level:?}").into_bytes());
    }
    if matches!(name, "LEONIDA_FAST_MATH" | "LEONIDA_FLM3") {
        return None;
    }
    value.map(|v| v.as_encoded_bytes().to_vec())
}
