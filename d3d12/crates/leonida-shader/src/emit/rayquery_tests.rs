//! Hardware ray tracing (`LEONIDA_HW_RT=1`, `lower/rayquery.rs`): the
//! lifting of the console's traversal loops to DXR 1.1 `RayQuery`.
//!
//! - A node test that is not a traversal loop (the synthetic program of
//!   `intersect_tests.rs`) is not lifted: the program keeps its software walk,
//!   unchanged, and says why.
//! - A `RayQuery` program as `rayquery.rs` emits it (handle in the entry, the
//!   structure at [`SLOT_TLAS_BASE`], `Proceed` loop, committed getters)
//!   passes `dxil.dll` and makes a compute pipeline on WARP with the root
//!   signature the host builds for it.
//! - Offline, by hand (`--ignored`): the title's ray-tracing programs of a
//!   local `known-shaders.bin` (`LEONIDA_KNOWN_SHADERS`, never in the
//!   repository), how many of their loops are lifted, and that every lifted
//!   one validates. It prints counts and the programs' short hashes only.
//!
//! Written for this tree; the lifting is ported from
//! Leslie-d-a/VIctory-NVIDIA-HWRT 570a7f7c, original by dakisback2 85b0b11b.

use super::bitcode::{Attr, Cast, Term, pred};
use super::intersect_tests::{WHOLE, native, program};
use super::shader::{SLOT_TLAS_BASE, Shader, rq_op};
use super::{HostShader, TEST_HW_RT, lower, validator};
use crate::native::HwStage;
use crate::{io, ir, resource, structure};

/// `TEST_HW_RT` set for the scope (and the host's 32-lane waves, as NVIDIA's).
struct HwRt(Option<bool>, Option<u32>);

impl HwRt {
    fn on(on: bool) -> Self {
        Self(TEST_HW_RT.replace(Some(on)), lower::TEST_HOST_WAVE.replace(Some(32)))
    }
}

impl Drop for HwRt {
    fn drop(&mut self) {
        TEST_HW_RT.set(self.0);
        lower::TEST_HOST_WAVE.set(self.1);
    }
}

fn lowered(words: &[u32]) -> (Vec<u8>, super::RayQueries) {
    let native = native(words);
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resources");
    let io = io::raise(&p, &native).expect("io::raise");
    let l = lower::lower(&lower::Parts {
        native: &native,
        p: &p,
        st: &st,
        io: &io,
        res: &res,
        inputs: Vec::new(),
        outputs: Vec::new(),
        prims: Vec::new(),
        mesh_stride: 0,
        mesh_compute: false,
    })
    .expect("lowered");
    assert!(l.tlas_srvs.is_empty() || l.ray_queries.lifted() > 0);
    (l.dxil, l.ray_queries)
}

#[test]
fn a_node_test_outside_a_traversal_loop_keeps_the_software_walk_and_says_why() {
    let words = program(true, WHOLE);
    let (off, none) = {
        let _g = HwRt::on(false);
        lowered(&words)
    };
    assert_eq!(none, super::RayQueries::default(), "nothing is counted with the switch off");
    let (on, rq) = {
        let _g = HwRt::on(true);
        lowered(&words)
    };
    assert_eq!(rq.found, [1, 0], "the one bvh64 site is found");
    assert_eq!(rq.lifted, [0, 0], "and not lifted");
    assert!(rq.tlas_srvs.is_empty());
    let why = rq.why.expect("a reason");
    assert!(why.contains("not inside a natural loop"), "{why}");
    let missed = {
        let _g = HwRt::on(false);
        let _m = Miss::on();
        lowered(&words).0
    };
    assert_ne!(missed, off, "the miss form is not the walk");
    assert_eq!(on, missed, "the program falls back to the software walk's miss form");
}

/// `LEONIDA_HW_RT_LIFT=0` (#3706 diagnostic): with hardware ray tracing on,
/// no loop is lifted and the program is the software walk's forced-miss
/// form, both node-test forms.
#[test]
fn with_hw_rt_lift_0_the_program_is_the_fallback_miss_form() {
    for wide in [true, false] {
        let words = program(wide, WHOLE);
        let missed = {
            let _g = HwRt::on(false);
            let _m = Miss::on();
            lowered(&words).0
        };
        let (unlifted, rq) = {
            let _g = HwRt::on(true);
            let old = super::TEST_HW_RT_LIFT.replace(Some(false));
            let out = lowered(&words);
            super::TEST_HW_RT_LIFT.set(old);
            out
        };
        assert_eq!(rq.lifted, [0, 0], "wide={wide}: nothing lifted");
        assert!(rq.tlas_srvs.is_empty(), "wide={wide}: no structure bound");
        assert_eq!(unlifted, missed, "wide={wide}: the fallback-miss form");
    }
}

/// `TEST_MISS` set for the scope (as `LEONIDA_BVH_MISS=1`).
struct Miss(bool);

impl Miss {
    fn on() -> Self {
        Self(super::lower::intersect::TEST_MISS.replace(true))
    }
}

impl Drop for Miss {
    fn drop(&mut self) {
        super::lower::intersect::TEST_MISS.set(self.0);
    }
}

/// With `LEONIDA_HW_RT=1` the title's builder never runs, so the console
/// structures are never written: a loop left on the software walk misses
/// every node even with `LEONIDA_BVH_MISS=0` (here: `TEST_MISS` off, the
/// switch unset), or it would walk memory nobody filled (#3706: a device
/// removal after about 100 s). Both node-test forms.
#[test]
fn with_hardware_ray_tracing_the_fallback_misses_even_with_bvh_miss_0() {
    for wide in [true, false] {
        let words = program(wide, WHOLE);
        assert!(!super::lower::intersect::TEST_MISS.get());
        let walk = {
            let _g = HwRt::on(false);
            lowered(&words).0
        };
        let missed = {
            let _g = HwRt::on(false);
            let _m = Miss::on();
            lowered(&words).0
        };
        let _g = HwRt::on(true);
        assert!(super::bvh_miss(), "wide={wide}: hardware path, the fallback misses");
        let (fallback, rq) = lowered(&words);
        assert_eq!(rq.lifted, [0, 0], "wide={wide}: not lifted, so the fallback");
        assert_ne!(fallback, walk, "wide={wide}: not the walk");
        assert_eq!(fallback, missed, "wide={wide}: the miss form");
    }
}

#[test]
fn a_node_test_of_the_32_bit_form_alone_is_not_lifted_either() {
    let words = program(false, WHOLE);
    let _g = HwRt::on(true);
    let (_, rq) = lowered(&words);
    assert_eq!(rq.found, [0, 1]);
    assert_eq!(rq.lifted, [0, 0]);
    assert!(rq.why.is_some());
}

/// A compute program as `emit_ray_query` builds one: the handle allocated in
/// the entry block, `TraceRayInline` on the structure at [`SLOT_TLAS_BASE`],
/// a `Proceed` loop committing non-opaque triangles, the committed getters,
/// stored to the root UAV `u0`.
fn ray_query_program() -> HostShader {
    let mut s = Shader::new(false);
    s.threads = Some([32, 1, 1]);
    let entry = s.entry;
    let tlas = s.root_tlas_handle(SLOT_TLAS_BASE);
    let uav = s.root_uav_handle(0);
    let rq = s.allocate_ray_query(entry, 0);
    let zero = s.m.i32(0);
    let mask = s.m.i32(0xFF);
    let f = |s: &mut Shader, x: f32| s.m.f32(x.to_bits());
    let (ox, oy, oz) = (f(&mut s, 0.25), f(&mut s, 0.25), f(&mut s, -2.0));
    let (dx, dy, dz) = (f(&mut s, 0.0), f(&mut s, 0.0), f(&mut s, 1.0));
    let (tmin, tmax) = (f(&mut s, 0.001), f(&mut s, 100.0));
    s.ray_query_trace_inline(entry, rq, tlas, zero, mask, [ox, oy, oz], tmin, [dx, dy, dz], tmax);
    let (head, body, commit, latch, done) =
        (s.m.new_block(), s.m.new_block(), s.m.new_block(), s.m.new_block(), s.m.new_block());
    s.m.terminate(entry, Term::Br(head));
    let more = s.ray_query_proceed(head, rq);
    s.m.terminate(head, Term::CondBr(more, body, done));
    let kind = s.ray_query_state_i32(body, rq, rq_op::CANDIDATE_TYPE);
    let triangle = s.m.cmp(body, pred::EQ, kind, zero);
    s.m.terminate(body, Term::CondBr(triangle, commit, latch));
    s.ray_query_commit_non_opaque(commit, rq);
    s.m.terminate(commit, Term::Br(latch));
    s.m.terminate(latch, Term::Br(head));
    let i32t = s.t.i32;
    let void = s.t.void;
    let status = s.ray_query_state_i32(done, rq, rq_op::COMMITTED_STATUS);
    let t = s.ray_query_state_f32(done, rq, rq_op::COMMITTED_RAY_T);
    let t = s.m.cast(done, Cast::Bitcast, t, i32t);
    let u = s.ray_query_state_vec_f32(done, rq, rq_op::COMMITTED_TRIANGLE_BARYCENTRICS, 0);
    let u = s.m.cast(done, Cast::Bitcast, u, i32t);
    let front = s.ray_query_state_i1(done, rq, rq_op::COMMITTED_TRIANGLE_FRONT_FACE);
    let front = s.m.cast(done, Cast::ZExt, front, i32t);
    let instance = s.ray_query_state_i32(done, rq, rq_op::COMMITTED_INSTANCE_ID);
    let row = s.ray_query_state_matrix_f32(done, rq, rq_op::COMMITTED_OBJ_TO_WORLD_3X4, 0, 3);
    let row = s.m.cast(done, Cast::Bitcast, row, i32t);
    let undef = s.m.undef(i32t);
    let (mask4, align) = (s.m.i8(15), s.m.i32(4));
    let (at0, at16) = (s.m.i32(0), s.m.i32(16));
    s.op(done, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, at0, undef, status, t, u, front, mask4, align]);
    s.op(done, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, at16, undef, instance, row, zero, zero, mask4, align]);
    s.m.terminate(done, Term::Ret);
    HostShader {
        half_views: Vec::new(),
        mesh_out: None,
        stage: HwStage::Cs,
        dxil: s.finish(),
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: vec![SLOT_TLAS_BASE],
        root_uavs: vec![0],
        root_indexed_views: Vec::new(),
        ray_queries: super::RayQueries {
            tlas_srvs: vec![(SLOT_TLAS_BASE, 1, 0)],
            found: [1, 0],
            lifted: [1, 0],
            why: None,
        },
    }
}

#[test]
fn a_ray_query_program_declares_inline_ray_tracing() {
    let cs = ray_query_program();
    let c = crate::dxbc::Container::parse(&cs.dxil).expect("a container");
    let sfi0 = c.part(crate::dxbc::FourCC(*b"SFI0")).expect("SFI0");
    let features = u64::from_le_bytes(sfi0.data[..8].try_into().expect("8 bytes"));
    assert_ne!(features & 0x10_0000, 0, "SFI0 declares Raytracing_Tier_1_1");
}

#[test]
fn a_ray_query_program_validates_and_makes_a_pipeline_on_warp() {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_FEATURE_D3D12_OPTIONS5, D3D12_FEATURE_DATA_D3D12_OPTIONS5, D3D12_RAYTRACING_TIER_1_1,
    };
    let mut cs = ray_query_program();
    match validator::Validator::load(validator::Validator::default_path().as_deref()) {
        Ok(mut v) => v.validate(&mut cs.dxil).expect("dxil.dll accepts the RayQuery program"),
        Err(e) => eprintln!("no dxil.dll ({e}): not validated"),
    }
    let host = super::host::Host::new(true).expect("WARP");
    let mut o5 = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    // SAFETY: the query writes the structure of the given size.
    let tier = unsafe {
        host.device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS5,
            (&raw mut o5).cast(),
            size_of_val(&o5) as u32,
        )
    }
    .is_ok()
        && o5.RaytracingTier.0 >= D3D12_RAYTRACING_TIER_1_1.0;
    if !tier {
        eprintln!("WARP without DXR 1.1 here: pipeline not made");
        return;
    }
    host.compute_pipeline(&cs).expect("a compute pipeline with the structure as root SRV t230");
}

/// `cargo test -p leonida-shader --features host rayquery_tests -- --ignored --nocapture`
/// with `LEONIDA_KNOWN_SHADERS` the path of a local `known-shaders.bin`.
#[test]
#[ignore = "reads a local shader cache of the title (LEONIDA_KNOWN_SHADERS)"]
fn the_local_shader_cache_lifts_its_ray_queries() {
    let Some(path) = std::env::var_os("LEONIDA_KNOWN_SHADERS") else {
        eprintln!("LEONIDA_KNOWN_SHADERS not set: skipped");
        return;
    };
    let bytes = std::fs::read(&path).expect("the shader cache");
    let _g = HwRt::on(true);
    let mut v = validator::Validator::load(validator::Validator::default_path().as_deref()).ok();
    let (mut programs, mut whole, mut partly, mut none, mut failed, mut invalid) = (0, 0, 0, 0, 0, 0);
    let (mut found, mut lifted) = ([0u32; 2], [0u32; 2]);
    let mut reasons: std::collections::BTreeMap<String, u32> = Default::default();
    let mut pos = 0;
    while pos + 37 <= bytes.len() {
        let hash = &bytes[pos + 1..pos + 9];
        let len = u32::from_le_bytes(bytes[pos + 33..pos + 37].try_into().expect("4")) as usize;
        pos += 37;
        let Some(container) = bytes.get(pos..pos + len) else { break };
        pos += len;
        let Ok(c) = crate::dxbc::Container::parse(container) else { continue };
        let Some(part) = c.part(crate::dxbc::FourCC::DXIL).or(c.part(crate::dxbc::FourCC::ACCC)) else {
            continue;
        };
        let Ok(natives) = crate::native_programs(part.data) else { continue };
        let walks = natives.iter().filter(|n| n.stage == HwStage::Cs).any(|n| {
            crate::gfx10::decode(&n.code).is_ok_and(|insts| {
                insts.iter().any(|i| i.name().is_some_and(|n| n.starts_with("image_bvh")))
            })
        });
        if !walks {
            continue;
        }
        programs += 1;
        let short: String = hash.iter().map(|b| format!("{b:02x}")).collect();
        match super::translate(container) {
            Ok(mut hs) => {
                let rq = &hs.ray_queries;
                for k in 0..2 {
                    found[k] += u32::from(rq.found[k]);
                    lifted[k] += u32::from(rq.lifted[k]);
                }
                if let Some(why) = &rq.why {
                    *reasons.entry(why.clone()).or_default() += 1;
                }
                let (n, m) = (rq.lifted(), rq.found());
                match (n, m) {
                    (0, _) => none += 1,
                    (n, m) if n == m => whole += 1,
                    _ => partly += 1,
                }
                eprintln!("{short} lifted {n} of {m} (bvh64 {}/{}, bvh32 {}/{}) {:?}", rq.lifted[0], rq.found[0], rq.lifted[1], rq.found[1], rq.why);
                if n > 0
                    && let Some(v) = v.as_mut()
                    && let Err(e) = v.validate(&mut hs.dxil)
                {
                    invalid += 1;
                    eprintln!("  {short} does not validate: {e}");
                }
            }
            Err(e) => {
                failed += 1;
                eprintln!("{short} not translated: {e}");
            }
        }
    }
    eprintln!(
        "ray-tracing programs {programs}: all lifted {whole}, partly {partly}, none {none}, not translated {failed}, lifted not validating {invalid}; loops bvh64 {}/{}, bvh32 {}/{}",
        lifted[0], found[0], lifted[1], found[1]
    );
    for (why, n) in &reasons {
        eprintln!("  {n:5} {why}");
    }
    assert_eq!(invalid, 0, "every lifted program validates");
}

/// The ray-query opcodes the lifted form emits are DXIL's own: each pair as
/// `dxc` 10.0.26100 (Windows SDK) wrote them for an HLSL shader calling every
/// `RayQuery` method (`dxc -T cs_6_5`, the `; RayQuery_<name>` comments). The
/// validator does not catch a swap of two ops of the same shape (the four
/// transform matrices were swapped before).
#[test]
fn the_ray_query_opcodes_are_dxils() {
    use super::shader::rq_op::*;
    let ops = [
        (ALLOCATE, 178),
        (TRACE_INLINE, 179),
        (PROCEED, 180),
        (ABORT, 181),
        (COMMIT_NON_OPAQUE_TRIANGLE, 182),
        (COMMITTED_STATUS, 184),
        (CANDIDATE_TYPE, 185),
        (CANDIDATE_OBJ_TO_WORLD_3X4, 186),
        (CANDIDATE_WORLD_TO_OBJ_3X4, 187),
        (COMMITTED_OBJ_TO_WORLD_3X4, 188),
        (COMMITTED_WORLD_TO_OBJ_3X4, 189),
        (CANDIDATE_TRIANGLE_FRONT_FACE, 191),
        (COMMITTED_TRIANGLE_FRONT_FACE, 192),
        (CANDIDATE_TRIANGLE_BARYCENTRICS, 193),
        (COMMITTED_TRIANGLE_BARYCENTRICS, 194),
        (RAY_FLAGS, 195),
        (WORLD_RAY_ORIGIN, 196),
        (WORLD_RAY_DIR, 197),
        (RAY_T_MIN, 198),
        (CANDIDATE_TRIANGLE_RAY_T, 199),
        (COMMITTED_RAY_T, 200),
        (CANDIDATE_INSTANCE_INDEX, 201),
        (CANDIDATE_INSTANCE_ID, 202),
        (CANDIDATE_GEOMETRY_INDEX, 203),
        (CANDIDATE_PRIMITIVE_INDEX, 204),
        (CANDIDATE_OBJECT_RAY_ORIGIN, 205),
        (CANDIDATE_OBJECT_RAY_DIR, 206),
        (COMMITTED_INSTANCE_INDEX, 207),
        (COMMITTED_INSTANCE_ID, 208),
        (COMMITTED_GEOMETRY_INDEX, 209),
        (COMMITTED_PRIMITIVE_INDEX, 210),
        (COMMITTED_OBJECT_RAY_ORIGIN, 211),
        (COMMITTED_OBJECT_RAY_DIR, 212),
        (CANDIDATE_INSTANCE_CONTRIBUTION, 214),
        (COMMITTED_INSTANCE_CONTRIBUTION, 215),
    ];
    for (i, (ours, dxil)) in ops.into_iter().enumerate() {
        assert_eq!(ours, dxil, "entry {i}");
    }
}

/// `LEONIDA_RAY_GUARDS` set for the scope (as `LEONIDA_RAY_GUARDS=1`).
struct Guards(Option<bool>);

impl Guards {
    fn on(on: Option<bool>) -> Self {
        Self(super::TEST_RAY_GUARDS.replace(on))
    }
}

impl Drop for Guards {
    fn drop(&mut self) {
        super::TEST_RAY_GUARDS.set(self.0);
    }
}

/// With the guards off (the default, or `0`) a lowered program is what it was before the switch
/// existed: asking for the guards off and not asking give the same bytes, for the programs the
/// lifting does and does not take. With them on, a program with no lifted loop is unchanged too.
#[test]
fn with_ray_guards_off_the_lowered_program_is_the_one_before() {
    for wide in [true, false] {
        let words = program(wide, WHOLE);
        let _hw = HwRt::on(true);
        let unset = {
            let _g = Guards::on(None);
            lowered(&words).0
        };
        let off = {
            let _g = Guards::on(Some(false));
            lowered(&words).0
        };
        let on = {
            let _g = Guards::on(Some(true));
            lowered(&words).0
        };
        assert_eq!(unset, off, "wide={wide}: off is unset");
        assert_eq!(unset, on, "wide={wide}: no lifted loop, nothing to guard");
    }
}

/// The switch is read by the translator, so its value joins the shader cache key
/// (`translation_fingerprint`, from the build script's list of `LEONIDA_*` names).
#[test]
fn the_shader_cache_key_holds_the_ray_guards_switch() {
    assert!(env!("LEONIDA_SHADER_SWITCHES").split(',').any(|n| n == "LEONIDA_RAY_GUARDS"));
}

/// The rays [`ray_valid`](super::lower::rayquery::ray_valid) tells: (origin, direction, tmin, tmax, valid).
const RAYS: [([f32; 3], [f32; 3], f32, f32, bool); 18] = [
    ([0.25, 0.25, -2.0], [0.0, 0.0, 1.0], 0.001, 100.0, true),
    ([0.0, 0.0, 0.0], [1.0, 2.0, 3.0], 0.0, 1.0e30, true),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 5.0, 5.0, true),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0e-30], 0.0, 1.0, true),
    ([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], 0.0, 1.0, false),
    ([0.0, f32::INFINITY, 0.0], [0.0, 0.0, 1.0], 0.0, 1.0, false),
    ([0.0, 0.0, f32::NEG_INFINITY], [0.0, 0.0, 1.0], 0.0, 1.0, false),
    ([0.0, 0.0, 0.0], [f32::NAN, 0.0, 1.0], 0.0, 1.0, false),
    ([0.0, 0.0, 0.0], [0.0, f32::INFINITY, 1.0], 0.0, 1.0, false),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 0.0, 1.0, false),
    ([0.0, 0.0, 0.0], [-0.0, -0.0, -0.0], 0.0, 1.0, false),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], -0.5, 1.0, false),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], f32::NAN, 1.0, false),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 2.0, 1.0, false),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.0, f32::NAN, false),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.0, f32::INFINITY, true),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.0, f32::NEG_INFINITY, false),
    ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0.0, f32::MAX, true),
];

/// A compute program that tells each of [`RAYS`] with the guard's own test and stores 1 or 0.
fn ray_valid_program() -> HostShader {
    let mut s = Shader::new(false);
    s.threads = Some([1, 1, 1]);
    let entry = s.entry;
    let uav = s.root_uav_handle(0);
    let (i32t, void) = (s.t.i32, s.t.void);
    let (mask4, align) = (s.m.i8(15), s.m.i32(4));
    let (one, zero) = (s.m.i32(1), s.m.i32(0));
    for (n, &(o, d, tmin, tmax, _)) in RAYS.iter().enumerate() {
        let f = |s: &mut Shader, x: f32| s.m.f32(x.to_bits());
        let origin = o.map(|x| f(&mut s, x));
        let dir = d.map(|x| f(&mut s, x));
        let (tmin, tmax) = (f(&mut s, tmin), f(&mut s, tmax));
        let valid = super::lower::rayquery::ray_valid(&mut s, entry, tmin, tmax, origin, dir);
        let word = s.m.select(entry, valid, one, zero);
        let at = s.m.i32(16 * n as u32);
        let undef = s.m.undef(i32t);
        s.op(entry, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[uav, at, undef, word, word, word, word, mask4, align]);
    }
    s.m.terminate(entry, Term::Ret);
    HostShader {
        half_views: Vec::new(),
        mesh_out: None,
        stage: HwStage::Cs,
        dxil: s.finish(),
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: Vec::new(),
        root_uavs: vec![0],
        root_indexed_views: Vec::new(),
        ray_queries: Default::default(),
    }
}

/// The guard's test says what [`RAYS`] says it should, run on WARP (and the hardware adapter).
#[test]
fn the_ray_guard_tells_the_rays_dxr_does_not_define() {
    use super::host::{Dispatch, Host, Root};
    let mut shader = ray_valid_program();
    match validator::Validator::load(validator::Validator::default_path().as_deref()) {
        Ok(mut v) => v.validate(&mut shader.dxil).expect("dxil.dll accepts the guard's program"),
        Err(e) => {
            eprintln!("no dxil.dll ({e}): the guard's program is not signed, not run");
            return;
        }
    }
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut ran = 0;
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {label} device; skipped");
            continue;
        };
        let (root, pso) = host.compute_pipeline(&shader).unwrap_or_else(|e| panic!("{label}: {e}"));
        let out = host
            .dispatch(
                &root,
                &pso,
                &Dispatch { roots: vec![(0, Root::Constants(vec![0])), (1, Root::Uav(4 * RAYS.len() as u32))], views: &[], samplers: &[], groups: [1, 1, 1] },
            )
            .unwrap_or_else(|e| panic!("{label}: dispatch failed: {e}"));
        for (n, &(o, d, tmin, tmax, valid)) in RAYS.iter().enumerate() {
            assert_eq!(out[0][4 * n], u32::from(valid), "{label}: ray {n}: {o:?} {d:?} tmin {tmin} tmax {tmax}");
        }
        ran += 1;
    }
    assert!(ran > 0, "no SM 6.6 device available");
}

/// A lane the guard turned away misses as DXR's own miss does: no hit, barycentrics 0, and t left at
/// the TMax from before the loop (not 0, which would read as a hit at the origin: a black shadow).
/// (No hand-written program is lifted here: the lifter needs the title's whole traversal loop.)
#[test]
fn a_guarded_miss_keeps_tmax_and_zeroes_only_the_hit_and_barycentrics() {
    use super::lower::rayquery::{LiveOutKind as K, zeroed_on_guarded_miss as zeroed};
    assert!(zeroed(K::CommittedHitSentinel) && zeroed(K::CommittedBaryU) && zeroed(K::CommittedBaryV));
    assert!(!zeroed(K::CommittedRayT), "t stays TMax");
    assert!(!zeroed(K::CommittedFrontFace) && !zeroed(K::IterOverflowZero));
}

/// What the host's table says of the first six slots, for [`slot_guard_program`]: nothing, a
/// structure, a buffer of 16-byte elements, a constant buffer's mark, a structure's mark with a raw
/// twin's bias bits (no such word is written: the whole dword is compared), a structure again.
const SLOT_WORDS: [u32; 6] = [
    0,
    super::SLOT_STRIDE_STRUCTURE,
    16,
    super::SLOT_STRIDE_CONSTANT,
    super::SLOT_STRIDE_STRUCTURE | 4 << super::VIEW_BIAS_SHIFT,
    super::SLOT_STRIDE_STRUCTURE,
];

/// The slots [`slot_guard_program`] asks of, and what the guard must say: the six of
/// [`SLOT_WORDS`], the last slot of the table (a structure's mark), and two past it (their clamped
/// word is that mark: not shown all the same).
const GUARDED_SLOTS: [(u32, bool); 9] = [
    (0, false),
    (1, true),
    (2, false),
    (3, false),
    (4, false),
    (5, true),
    (super::SLOT_STRIDES_COUNT - 1, true),
    (super::SLOT_STRIDES_COUNT, false),
    (u32::MAX, false),
];

/// The host's table for [`slot_guard_program`]: [`SLOT_WORDS`], zeros, and a structure's mark at the end.
fn slot_table() -> Vec<u32> {
    let mut words = vec![0; super::SLOT_STRIDES_COUNT as usize];
    words[..SLOT_WORDS.len()].copy_from_slice(&SLOT_WORDS);
    *words.last_mut().unwrap() = super::SLOT_STRIDE_STRUCTURE;
    words
}

/// A compute program that asks of each slot of [`GUARDED_SLOTS`] whether it shows a structure, with
/// the lifted query's own functions (`slot_shows_structure`, then `with_slot_guard` with a ray guard
/// that holds for the even slots), and stores per slot: the test alone, the test with the ray guard,
/// the clamped slot, and the test with no ray guard (`None`) as a 1 or a 0.
fn slot_guard_program() -> HostShader {
    let mut s = Shader::new(false);
    s.threads = Some([1, 1, 1]);
    let entry = s.entry;
    let uav = s.root_uav_handle(0);
    let (i32t, void) = (s.t.i32, s.t.void);
    let (mask4, align) = (s.m.i8(15), s.m.i32(4));
    let (one, zero) = (s.m.i32(1), s.m.i32(0));
    for (n, &(slot, _)) in GUARDED_SLOTS.iter().enumerate() {
        let slot_v = s.m.i32(slot);
        let (clamped, shown) = super::lower::rayquery::slot_shows_structure(&mut s, entry, slot_v);
        let ray_guard = s.m.bool(n % 2 == 0);
        let both = super::lower::rayquery::with_slot_guard(&mut s, entry, Some(ray_guard), Some(shown)).expect("a guard");
        let alone = super::lower::rayquery::with_slot_guard(&mut s, entry, None, Some(shown)).expect("a guard");
        let words = [s.m.select(entry, shown, one, zero), s.m.select(entry, both, one, zero), clamped, s.m.select(entry, alone, one, zero)];
        let at = s.m.i32(16 * n as u32);
        let undef = s.m.undef(i32t);
        s.op(
            entry,
            "rawBufferStore.i32",
            Attr::NoUnwind,
            void,
            140,
            &[uav, at, undef, words[0], words[1], words[2], words[3], mask4, align],
        );
    }
    s.m.terminate(entry, Term::Ret);
    HostShader {
        half_views: Vec::new(),
        mesh_out: None,
        stage: HwStage::Cs,
        dxil: s.finish(),
        user_data: Vec::new(),
        samplers: Vec::new(),
        static_samplers: Vec::new(),
        root_cbvs: Vec::new(),
        root_srvs: vec![super::SLOT_TABLE_STRIDES],
        root_uavs: vec![0],
        root_indexed_views: Vec::new(),
        ray_queries: Default::default(),
    }
}

/// A ray query whose structure the program picks from the heap traces a slot only where the host's
/// word for it is a structure's mark: not a buffer's, a constant buffer's nor an empty slot's, and
/// not a slot past the table. The functions `emit_ray_query` builds the guard with
/// (`slot_shows_structure`, `with_slot_guard`), run on WARP (and the hardware adapter). No test
/// lifts a traversal loop that takes its structure from the heap (the loops of `intersect_tests.rs`
/// are not lifted; the offline cache test lifts the title's), so the call in `emit_ray_query` is
/// held by the compiler alone: both results are used there, or the build warns.
#[test]
fn the_slot_guard_tells_the_slots_that_show_a_structure() {
    use super::host::{Dispatch, Host, Root};
    let mut shader = slot_guard_program();
    match validator::Validator::load(validator::Validator::default_path().as_deref()) {
        Ok(mut v) => v.validate(&mut shader.dxil).expect("dxil.dll accepts the guard's program"),
        Err(e) => {
            eprintln!("no dxil.dll ({e}); skipped");
            return;
        }
    }
    let _one = super::valu_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut ran = 0;
    for (label, warp) in [("hardware", false), ("warp", true)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {label} device; skipped");
            continue;
        };
        let (root, pso) = host.compute_pipeline(&shader).unwrap_or_else(|e| panic!("{label}: {e}"));
        let table = super::host::strides_root(&shader, slot_table()).expect("the program reads the table of the slots' words");
        let roots = vec![(0, Root::Constants(vec![0])), (1, Root::Uav(16 * GUARDED_SLOTS.len() as u32)), table];
        let out = host
            .dispatch(&root, &pso, &Dispatch { roots, views: &[], samplers: &[], groups: [1, 1, 1] })
            .unwrap_or_else(|e| panic!("{label}: dispatch failed: {e}"));
        for (n, &(slot, shown)) in GUARDED_SLOTS.iter().enumerate() {
            let got = &out[0][4 * n..4 * n + 4];
            let last = super::SLOT_STRIDES_COUNT - 1;
            assert_eq!(got[0], u32::from(shown), "{label}: slot {slot:#x}");
            assert_eq!(got[1], u32::from(shown && n % 2 == 0), "{label}: slot {slot:#x} with a ray guard that holds {}", n % 2 == 0);
            assert_eq!(got[2], slot.min(last), "{label}: slot {slot:#x} is taken inside the table");
            assert_eq!(got[3], u32::from(shown), "{label}: slot {slot:#x} with no ray guard");
        }
        ran += 1;
    }
    assert!(ran > 0, "no SM 6.6 device available");
}

/// The trace condition of a heap query is the slot's test and the ray guard's: `with_slot_guard`
/// gives none where there is neither (a root query with the ray guards off), the one that is there
/// where there is one, and an `and` of the two where there are both.
#[test]
fn the_trace_condition_holds_the_slot_test() {
    let mut s = Shader::new(false);
    let entry = s.entry;
    let (a, b) = (s.m.bool(true), s.m.bool(false));
    assert_eq!(super::lower::rayquery::with_slot_guard(&mut s, entry, None, None), None);
    assert_eq!(super::lower::rayquery::with_slot_guard(&mut s, entry, Some(a), None), Some(a));
    assert_eq!(super::lower::rayquery::with_slot_guard(&mut s, entry, None, Some(b)), Some(b));
    let both = super::lower::rayquery::with_slot_guard(&mut s, entry, Some(a), Some(b)).expect("a guard");
    assert!(both != a && both != b, "an `and` of the two");
}
