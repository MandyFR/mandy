//! Xbox Series shaders to host shaders.
//!
//! An Xbox Series shader is a standard DXBC container ([`dxbc`]). Its `DXIL`
//! part ([`dxil`]) may carry Xbox additions around the LLVM bitcode: an
//! `XDAT` table before it indexing blobs after it, among them `xbop`
//! (compiler options) and the zlib-compressed GFX10 code. The bitcode may use
//! console-only intrinsics, so the GFX10 code is translated in general.

pub mod bvh;
pub mod dxbc;
pub mod dxil;
pub mod emit;
pub mod gfx10;
pub mod io;
pub mod ir;
pub mod native;
pub mod resource;
pub mod revision;
pub mod spill;
pub mod structure;
mod switched;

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

/// Subsystem sources of single programs, which [`emit::rules_for`] marks as reached by them (by
/// name: a change of one of them is a change of the converter, [`revision`]) (`emit/rayquery.rs` and
/// `emit/sites/plan.rs` for inline ray-query sites, `emit/alike.rs` for
/// `by_hash::ALIKE`, `emit/own_bits.rs` for wave64 CS > 32 threads on wave32
/// hosts, `emit/bitcode/pairs.rs` for `Rule::LanePairs`, `emit/intersect.rs`
/// for BVH ray-intersection opcodes, `emit/lower/perm.rs` for `v_perm_b32` /
/// `v_movrel*`, and `emit/counted.rs` for shaders with backward branches).
pub(crate) const SCOPED_ALIKE: &str = include_str!("emit/alike.rs");
pub(crate) const SCOPED_OWN_BITS: &str = include_str!("emit/own_bits.rs");
pub(crate) const SCOPED_RAYQUERY: &str = include_str!("emit/rayquery.rs");
pub(crate) const SCOPED_SITES_PLAN: &str = include_str!("emit/sites/plan.rs");
pub(crate) const SCOPED_PAIRS: &str = include_str!("emit/bitcode/pairs.rs");
pub(crate) const SCOPED_INTERSECT: &str = include_str!("emit/intersect.rs");
pub(crate) const SCOPED_PERM: &str = include_str!("emit/lower/perm.rs");
pub(crate) const SCOPED_COUNTED: &str = include_str!("emit/counted.rs");
/// F1's screen effects (`emit/postfx.rs`): keyed only in the programs they change
/// (`emit::postfx_key`).
pub(crate) const SCOPED_POSTFX: &str = include_str!("emit/postfx.rs");

/// The translator's core sources, by which translations kept on disk tell
/// whether this translator made them (`leonida-native-gpu` `shader_cache`): a
/// rebuild that changed no file here keeps them (the fork an earlier port-amd,
/// 4436f8f1).
///
/// Excluded here (all verified in `tests/sources.rs`):
/// - Data files of rules by hash (`emit/by_hash/*.rs`, `emit/sites/table.rs`):
///   keyed per program via [`emit::rules_for`].
/// - Scoped subsystem implementations ([`scoped_sources`]): keyed per matching
///   program inside [`emit::rules_for`].
/// - Auxiliary/test/non-translator sources ([`aux_sources`]): never executed
///   by [`emit::translate`] or [`emit::translate_quad_masked`].
pub fn sources() -> &'static [&'static str] {
    &[
        include_str!("bvh.rs"),
        include_str!("dxbc.rs"),
        include_str!("dxil.rs"),
        include_str!("emit/abi.rs"),
        include_str!("emit/bitcode.rs"),
        include_str!("emit/leave.rs"),
        include_str!("emit/bitcode/ahead.rs"),
        include_str!("emit/bitcode/fastfp.rs"),
        include_str!("emit/bitcode/opt.rs"),
        include_str!("emit/bitcode/opt/both_words.rs"),
        include_str!("emit/bitcode/opt/guards.rs"),
        include_str!("emit/bitcode/opt/lean.rs"),
        include_str!("emit/bitcode/opt/lean/fields.rs"),
        include_str!("emit/bitcode/opt/lean/fractions.rs"),
        include_str!("emit/bitcode/opt/lean/killed.rs"),
        include_str!("emit/bitcode/opt/lean/forms.rs"),
        include_str!("emit/bitcode/opt/lean/guarded.rs"),
        include_str!("emit/bitcode/opt/lean/mesh.rs"),
        include_str!("emit/bitcode/opt/lean/outputs.rs"),
        include_str!("emit/bitcode/opt/lean/parts.rs"),
        include_str!("emit/bitcode/opt/lean/rounds.rs"),
        include_str!("emit/bitcode/opt/lean/tables.rs"),
        include_str!("emit/bitcode/opt/more.rs"),
        include_str!("emit/bitcode/opt/more/lanes.rs"),
        include_str!("emit/bitcode/opt/more/scan.rs"),
        include_str!("emit/bitcode/opt/more/values.rs"),
        include_str!("emit/bitcode/opt/quad_gradients.rs"),
        include_str!("emit/bitcode/opt/sides.rs"),
        include_str!("emit/bitcode/weave.rs"),
        include_str!("emit/by_hash.rs"),
        include_str!("emit/clip.rs"),
        include_str!("emit/container.rs"),
        include_str!("emit/folded_groups.rs"),
        include_str!("emit/halves.rs"),
        include_str!("emit/handed.rs"),
        include_str!("emit/lower.rs"),
        include_str!("emit/lower/glass_smudge.rs"),
        include_str!("emit/lower/joined_adds.rs"),
        include_str!("emit/lower/raw_light.rs"),
        include_str!("emit/lower/raw_rays.rs"),
        include_str!("emit/lower/reflection_color.rs"),
        include_str!("emit/lower/store_waits.rs"),
        include_str!("emit/lower/tables.rs"),
        include_str!("emit/made.rs"),
        include_str!("emit/meshexact.rs"),
        include_str!("emit/mod.rs"),
        include_str!("emit/packed.rs"),
        include_str!("emit/sampler.rs"),
        include_str!("emit/shader.rs"),
        include_str!("emit/sites.rs"),
        include_str!("emit/thirds.rs"),
        include_str!("emit/threading.rs"),
        include_str!("emit/typed_counts.rs"),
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
        include_str!("switched.rs"),
    ]
}

/// Optional translation subsystems hashed per-program in [`emit::rules_for`]
/// rather than globally in [`sources`].
pub fn scoped_sources() -> &'static [&'static str] {
    &[
        SCOPED_ALIKE,
        SCOPED_OWN_BITS,
        SCOPED_RAYQUERY,
        SCOPED_SITES_PLAN,
        SCOPED_PAIRS,
        SCOPED_INTERSECT,
        SCOPED_PERM,
        SCOPED_COUNTED,
        SCOPED_POSTFX,
    ]
}

/// Crate source files outside shader translation (`emit::translate` /
/// `emit::translate_quad_masked`): offline tests, host D3D12 test runner,
/// DXIL validator wrapper, the synthetic geometry shader `rect_list_gs`, and
/// `ir.rs`'s tests (`ir/tests.rs`, compiled by tests only) and the numbers kept translations
/// go by (`revision.rs`).
pub fn aux_sources() -> &'static [&'static str] {
    &[
        include_str!("emit/bitcode/ahead/tests.rs"),
        include_str!("emit/bitcode/opt/guards/tests.rs"),
        include_str!("emit/bitcode/opt/lean/fields/tests.rs"),
        include_str!("emit/bitcode/opt/lean/fractions/tests.rs"),
        include_str!("emit/bitcode/opt/lean/killed/tests.rs"),
        include_str!("emit/bitcode/opt/lean/outputs/tests.rs"),
        include_str!("emit/bitcode/opt/lean/rounds/tests.rs"),
        include_str!("emit/bitcode/opt/lean/tables/tests.rs"),
        include_str!("emit/bitcode/opt/lean/tests.rs"),
        include_str!("emit/bitcode/opt/lean/waves_tests.rs"),
        include_str!("emit/bitcode/opt/more/tests.rs"),
        include_str!("emit/bitcode/opt/quad_gradients/tests.rs"),
        include_str!("emit/bitcode/opt/sides/tests.rs"),
        include_str!("emit/bitcode/weave/tests.rs"),
        include_str!("emit/buffer_tests.rs"),
        include_str!("emit/cards_tests.rs"),
        include_str!("emit/fastfp_tests.rs"),
        include_str!("emit/packed_tests.rs"),
        include_str!("emit/lower/switched_tests.rs"),
        include_str!("emit/host.rs"),
        include_str!("emit/rect.rs"),
        include_str!("emit/validator.rs"),
        include_str!("ir/tests.rs"),
        include_str!("revision.rs"),
    ]
}

/// The switches the translation of a shader reads (`LEONIDA_NATIVE_...`): part of
/// what a kept translation was made with.
pub const SWITCHES: &[&str] = &[
    "LEONIDA_NATIVE_CBUF_DWORD",
    "LEONIDA_NATIVE_CLASS_CONE",
    "LEONIDA_NATIVE_EARLY_DEPTH",
    "LEONIDA_NATIVE_FAST_FP",
    "LEONIDA_NATIVE_GUARDED_SELECTS",
    "LEONIDA_NATIVE_LAYER_GRADIENTS",
    "LEONIDA_NATIVE_LICM_CBUF",
    "LEONIDA_NATIVE_LOOP_ALIKE",
    "LEONIDA_NATIVE_LOOP_REPORT",
    "LEONIDA_NATIVE_MESH_EDGE_FLAGS",
    "LEONIDA_NATIVE_MESH_EXACT",
    "LEONIDA_NATIVE_MOVREL_WATERFALL",
    "LEONIDA_NATIVE_OPT_MORE",
    "LEONIDA_NATIVE_PAIRED_LANE_READS",
    "LEONIDA_NATIVE_ROOT_CONSTANTS",
    "LEONIDA_NATIVE_ROOT_LISTS",
    "LEONIDA_NATIVE_RR",
    "LEONIDA_NATIVE_SHADER_BYTES_APART",
    "LEONIDA_NATIVE_SHADER_CABLES",
    "LEONIDA_NATIVE_SHADER_CHANGES_ONCE",
    "LEONIDA_NATIVE_SHADER_DWORD_COMPARES",
    "LEONIDA_NATIVE_SHADER_ENDLESS_LIGHT",
    "LEONIDA_NATIVE_SHADER_EXACT_REPLACEMENTS",
    "LEONIDA_NATIVE_SHADER_FIELDS_ONCE",
    "LEONIDA_NATIVE_SHADER_FOG_BURSTS",
    "LEONIDA_NATIVE_SHADER_FOG_EXACT",
    "LEONIDA_NATIVE_SHADER_FOG_TRANSLATED",
    "LEONIDA_NATIVE_SHADER_FRACTIONS_PLAIN",
    "LEONIDA_NATIVE_SHADER_HEAP_INDICES_APART",
    "LEONIDA_NATIVE_SHADER_HELPER_AT_ENTRY",
    "LEONIDA_NATIVE_SHADER_JOINED_ADDITIONS",
    "LEONIDA_NATIVE_SHADER_KILLS_FORGOTTEN",
    "LEONIDA_NATIVE_SHADER_LDS_FENCE",
    "LEONIDA_NATIVE_SHADER_LEAN_BOUNDS",
    "LEONIDA_NATIVE_SHADER_LEAN_GUARDS",
    "LEONIDA_NATIVE_SHADER_LEAN_READS",
    "LEONIDA_NATIVE_SHADER_LEAN_REPEATED_TESTS",
    "LEONIDA_NATIVE_SHADER_LEAN_VALUES",
    "LEONIDA_NATIVE_SHADER_LEAN_WAVES",
    "LEONIDA_NATIVE_SHADER_LIGHT_APART",
    "LEONIDA_NATIVE_SHADER_LOOP_LIMIT",
    "LEONIDA_NATIVE_SHADER_MESH_ROWS",
    "LEONIDA_NATIVE_SHADER_NONUNIFORM_HELPER",
    "LEONIDA_NATIVE_SHADER_NO_LIVE_QUADS",
    "LEONIDA_NATIVE_SHADER_ONCE_AHEAD",
    "LEONIDA_NATIVE_SHADER_ONCE_BEHIND",
    "LEONIDA_NATIVE_SHADER_ONCE_FOR_ROUNDS",
    "LEONIDA_NATIVE_SHADER_OPT",
    "LEONIDA_NATIVE_SHADER_OUTPUTS_ONCE",
    "LEONIDA_NATIVE_SHADER_RAY_SOUND",
    "LEONIDA_NATIVE_SHADER_ROWS_ONCE",
    "LEONIDA_NATIVE_SHADER_SPLIT_JOINS",
    "LEONIDA_NATIVE_SHADER_LOOPS_LEAVE",
    "LEONIDA_NATIVE_SHADER_PROBE_LOOP",
    "LEONIDA_NATIVE_SHADER_QUADS_IN_TWO",
    "LEONIDA_NATIVE_SHADER_SUN_TRANSLATED",
    "LEONIDA_NATIVE_SHADER_TYPED_COUNTS",
    "LEONIDA_NATIVE_SHADER_VIEW_ENDS",
    "LEONIDA_NATIVE_SHADER_VIEW_ENDS_ALL",
    "LEONIDA_NATIVE_SHADER_WHOLE_WAVES",
    "LEONIDA_NATIVE_SMEM_VEC",
];
