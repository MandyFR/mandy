use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{E_ABORT, E_INVALIDARG, E_OUTOFMEMORY};
use windows::Win32::Graphics::Direct3D12::D3D12_RASTERIZER_DESC;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;

use super::{DEPTH_16_STENCIL, Fallback, GraphicsState, depth16_bias, host_bias, with_rect_fallback};

/// A state with one input element per record: `[semantic_index, format,
/// input_slot, aligned_byte_offset, input_slot_class, instance_data_step_rate]`.
fn state_with(fields: &[[u32; 6]]) -> GraphicsState {
    let names: Vec<_> = fields
        .iter()
        .map(|f| std::ffi::CString::new(format!("SEM{}", f[0])).unwrap())
        .collect();
    let mut graphics = GraphicsState::default();
    graphics.set_input_layout(names, fields.iter().copied());
    graphics
}

const PER_VERTEX: u32 = 0;

#[test]
fn elements_keeps_the_offsets_of_valid_records() {
    // A 4-byte format at offset 16, then an appended 4-byte element: the
    // offsets the pre-fix code produced must be the ones it still produces.
    let graphics = state_with(&[
        [0, 41, 0, 16, PER_VERTEX, 0],
        [1, 41, 0, u32::MAX, PER_VERTEX, 0],
    ]);
    let elements = graphics.elements();
    assert_eq!(elements.len(), 2);
    assert_eq!(elements[0].offset, 16);
    assert_eq!(elements[1].offset, 20);
    assert_eq!(elements[0].slot, 0);
    assert_eq!(elements[1].slot, 0);
}

#[test]
fn elements_saturates_the_running_offset_near_u32_max() {
    // A record with AlignedByteOffset = u32::MAX - 1 and a 4-byte format,
    // then an appended element: pre-fix the running offset panicked in
    // debug and wrapped to 2 in release, so the appended element read
    // offset 2; it must now saturate at u32::MAX.
    let graphics = state_with(&[
        [0, 41, 0, u32::MAX - 1, PER_VERTEX, 0],
        [1, 41, 0, u32::MAX, PER_VERTEX, 0],
    ]);
    let elements = graphics.elements();
    assert_eq!(elements.len(), 2);
    assert_eq!(elements[0].offset, u32::MAX - 1);
    assert_eq!(elements[1].offset, u32::MAX);
}

/// What a creation does: made, refused by the host, or passed over
/// because its blob is on disk (`super::super::library::unless_kept`).
#[derive(Clone, Copy)]
enum Outcome {
    Made,
    Refused,
    OutOfMemory,
    DeviceRemoved,
    PassedOver,
}

/// Runs [`with_rect_fallback`] with creations that end as `outcomes`, in
/// order; returns how it ended, the stages asked for, and the retries.
fn run(gs: bool, outcomes: &[Outcome]) -> (Fallback<u32>, Vec<bool>, u32) {
    // Like `super::super::library::naming`: about the last creation.
    let passed = Cell::new(false);
    let asked = RefCell::new(Vec::new());
    let retries = Cell::new(0);
    let made = with_rect_fallback(
        gs,
        |with_gs| {
            let mut asked = asked.borrow_mut();
            let outcome = outcomes[asked.len()];
            asked.push(with_gs);
            passed.set(matches!(outcome, Outcome::PassedOver));
            match outcome {
                Outcome::Made => Ok(7),
                Outcome::Refused => Err(E_INVALIDARG.into()),
                Outcome::OutOfMemory => Err(E_OUTOFMEMORY.into()),
                Outcome::DeviceRemoved => Err(DXGI_ERROR_DEVICE_REMOVED.into()),
                Outcome::PassedOver => Err(E_ABORT.into()),
            }
        },
        || passed.get(),
        || retries.set(retries.get() + 1),
    );
    (made, asked.into_inner(), retries.get())
}

#[test]
fn the_fallback_without_the_geometry_stage_passed_over_is_not_refused() {
    // The geometry stage refused, the pipeline without it on disk: a warm
    // start, nothing for the host to refuse.
    let (made, asked, retries) = run(true, &[Outcome::Refused, Outcome::PassedOver]);
    assert!(matches!(made, Fallback::PassedOver), "{made:?}");
    assert_eq!(asked, [true, false]);
    assert_eq!(retries, 1);
}

#[test]
fn a_pipeline_passed_over_with_the_geometry_stage_is_not_tried_without_it() {
    let (made, asked, retries) = run(true, &[Outcome::PassedOver]);
    assert!(matches!(made, Fallback::PassedOver), "{made:?}");
    assert_eq!(asked, [true]);
    assert_eq!(retries, 0);
}

#[test]
fn a_geometry_stage_the_host_refuses_falls_back_without_it() {
    let (made, asked, retries) = run(true, &[Outcome::Refused, Outcome::Made]);
    assert!(matches!(made, Fallback::Made(7, false)), "{made:?}");
    assert_eq!(asked, [true, false]);
    assert_eq!(retries, 1);
}

#[test]
fn a_gone_device_is_not_asked_again_without_the_geometry_stage() {
    let (made, asked, retries) = run(true, &[Outcome::DeviceRemoved, Outcome::Made]);
    assert!(
        matches!(made, Fallback::Refused(ref e) if e.code() == DXGI_ERROR_DEVICE_REMOVED),
        "{made:?}"
    );
    assert_eq!(asked, [true]);
    assert_eq!(retries, 0);
}

#[test]
fn a_shortage_of_memory_with_the_geometry_stage_still_falls_back_without_it() {
    let (made, asked, retries) = run(true, &[Outcome::OutOfMemory, Outcome::Made]);
    assert!(matches!(made, Fallback::Made(7, false)), "{made:?}");
    assert_eq!(asked, [true, false]);
    assert_eq!(retries, 1);
}

#[test]
fn refused_with_and_without_the_geometry_stage_is_refused() {
    let (made, asked, _) = run(true, &[Outcome::Refused, Outcome::Refused]);
    assert!(
        matches!(made, Fallback::Refused(ref e) if e.code() == E_INVALIDARG),
        "{made:?}"
    );
    assert_eq!(asked, [true, false]);
}

#[test]
fn a_pipeline_made_with_the_geometry_stage_keeps_it() {
    let (made, asked, retries) = run(true, &[Outcome::Made]);
    assert!(matches!(made, Fallback::Made(7, true)), "{made:?}");
    assert_eq!(asked, [true]);
    assert_eq!(retries, 0);
}

#[test]
fn without_a_geometry_stage_a_refusal_is_not_retried() {
    let (made, asked, retries) = run(false, &[Outcome::Refused]);
    assert!(matches!(made, Fallback::Refused(_)), "{made:?}");
    assert_eq!(asked, [false]);
    assert_eq!(retries, 0);
    let (made, ..) = run(false, &[Outcome::PassedOver]);
    assert!(matches!(made, Fallback::PassedOver), "{made:?}");
}

/// A translated vertex program for [`each_stage_runs_the_form_its_pipeline_needs`]: whether its
/// translation exports 16-bit pairs packed, and whether its code is a replacement's.
fn translated(packed_outputs: bool, replaced: bool) -> super::Translated {
    translated_as(leonida_shader::HwStage::Vs, packed_outputs, replaced)
}

/// [`translated`], a program of stage `stage` (a vertex or a mesh program).
fn translated_as(
    stage: leonida_shader::HwStage,
    packed_outputs: bool,
    replaced: bool,
) -> super::Translated {
    super::Translated {
        host: leonida_shader::emit::HostShader {
            stage,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            table_lists: Vec::new(),
            root_constants: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            half_views: Vec::new(),
            half_accesses: 0,
            lds_meetings: [0; 2],
            constant_reads: Vec::new(),
            slot_views: Vec::new(),
            packed_outputs,
        },
        used: Vec::new(),
        stores: false,
        stores_by_address: false,
        stores_images: false,
        threads: None,
        replaced,
    }
}

/// The translation each stage of a graphics pipeline runs, from its first stage's and its pixel
/// stage's translations (the plain ones), whether it is a quad mask variant and what it draws: the
/// first stage unpacked where the pixel is a replacement (its signature declares the pairs
/// unpacked) and the first stage packs; both unpacked (the pixel's quad mask variant too) for
/// rectangle lists, lines and points whose first stage packs (the geometry stage's fourth corner
/// would copy a packed dword; a line's third vertex and a point's second and third are not
/// defined); else each as it is. A pipeline without a pixel program (the quad mask stage made for
/// it reads only the position) runs its first stage's as it is; a replaced first stage runs its
/// own code, and a translated pixel beside it runs unpacked (the quad mask variant too), whether
/// the first stage's translation packs or not, and whether it is a vertex or a mesh program.
#[test]
fn each_stage_runs_the_form_its_pipeline_needs() {
    use super::super::Form::{Plain, QuadMasked, QuadMaskedUnpacked, Unpacked};
    use super::stage_forms;
    use leonida_shader::emit::hpairs::Primitive::{self, Lines, Points, Rectangles, Triangles};
    let t = translated;
    let (packs, plain, replaced, both) = (
        t(true, false),
        t(false, false),
        t(false, true),
        t(true, true),
    );
    // Mesh programs as first stages: one that packs, and replaced ones (packing or not).
    let ms = |packs, replaced| translated_as(leonida_shader::HwStage::Ms, packs, replaced);
    let (mesh_packs, mesh_replaced, mesh_both) = (ms(true, false), ms(false, true), ms(true, true));
    type Case<'a> = (
        (
            &'a super::Translated,
            Option<&'a super::Translated>,
            bool,
            Primitive,
        ),
        (super::super::Form, Option<super::super::Form>),
    );
    // (first, pixel, quad, primitive) -> (first's form, pixel's form)
    let mut cases: Vec<Case> = Vec::new();
    for primitive in [Triangles, Rectangles, Lines, Points] {
        let whole = primitive != Triangles;
        let unpacked = if whole { Unpacked } else { Plain };
        let quad_unpacked = if whole {
            QuadMaskedUnpacked
        } else {
            QuadMasked
        };
        cases.extend([
            (
                (&packs, Some(&replaced), false, primitive),
                (Unpacked, Some(Plain)),
            ),
            (
                (&packs, Some(&replaced), true, primitive),
                (Unpacked, Some(QuadMasked)),
            ),
            (
                (&packs, Some(&plain), false, primitive),
                (unpacked, Some(unpacked)),
            ),
            (
                (&packs, Some(&plain), true, primitive),
                (unpacked, Some(quad_unpacked)),
            ),
            ((&packs, None, false, primitive), (Plain, None)),
            ((&packs, None, true, primitive), (Plain, None)),
            (
                (&plain, Some(&replaced), false, primitive),
                (Plain, Some(Plain)),
            ),
            (
                (&plain, Some(&plain), false, primitive),
                (Plain, Some(Plain)),
            ),
            (
                (&plain, Some(&plain), true, primitive),
                (Plain, Some(QuadMasked)),
            ),
            (
                (&both, Some(&replaced), false, primitive),
                (Plain, Some(Plain)),
            ),
            (
                (&both, Some(&plain), false, primitive),
                (Plain, Some(Unpacked)),
            ),
            (
                (&both, Some(&plain), true, primitive),
                (Plain, Some(QuadMaskedUnpacked)),
            ),
            (
                (&replaced, Some(&plain), false, primitive),
                (Plain, Some(Unpacked)),
            ),
            (
                (&replaced, Some(&plain), true, primitive),
                (Plain, Some(QuadMaskedUnpacked)),
            ),
            (
                (&replaced, Some(&replaced), false, primitive),
                (Plain, Some(Plain)),
            ),
            ((&replaced, None, false, primitive), (Plain, None)),
            (
                (&mesh_packs, Some(&replaced), false, primitive),
                (Unpacked, Some(Plain)),
            ),
            (
                (&mesh_packs, Some(&plain), false, primitive),
                (unpacked, Some(unpacked)),
            ),
            (
                (&mesh_replaced, Some(&plain), false, primitive),
                (Plain, Some(Unpacked)),
            ),
            (
                (&mesh_replaced, Some(&plain), true, primitive),
                (Plain, Some(QuadMaskedUnpacked)),
            ),
            (
                (&mesh_both, Some(&plain), false, primitive),
                (Plain, Some(Unpacked)),
            ),
            (
                (&mesh_replaced, Some(&replaced), false, primitive),
                (Plain, Some(Plain)),
            ),
        ]);
    }
    for ((first, pixel, quad, primitive), want) in cases {
        let what = (
            first.host.stage,
            first.host.packed_outputs,
            first.replaced,
            pixel.map(|p| p.replaced),
            quad,
            primitive,
        );
        assert_eq!(stage_forms(first, pixel, quad, primitive), want, "{what:?}");
    }
}

/// A graphics state whose topology type is `topology` (D3D12's: 1 points, 2 lines, 3 triangles, 4
/// patches; the console's: 19 rectangle lists, 32 quads).
fn state_of(topology: i32) -> GraphicsState {
    GraphicsState {
        topology: windows::Win32::Graphics::Direct3D12::D3D12_PRIMITIVE_TOPOLOGY_TYPE(topology),
        ..Default::default()
    }
}

/// A pipeline's stages take their forms from its graphics state's topology type: one of
/// rectangle lists (19), lines (2) or points (1) whose first stage packs runs both stages unpacked
/// (the quad mask variant's pixel too), and so does none of the others (undefined, triangles,
/// patches, the console's quads, which the host draws as triangles) or one without a graphics
/// state, which run as the quad flag alone says; beside a replaced pixel the first stage runs
/// unpacked whatever the type, and beside a replaced first stage the pixel; a first stage that
/// packs nothing runs as it is.
#[test]
fn each_topology_type_picks_the_forms_of_its_stages() {
    use super::super::Form::{Plain, QuadMasked, QuadMaskedUnpacked, Unpacked};
    use super::forms_for;
    let (packs, plain, replaced) = (
        translated(true, false),
        translated(false, false),
        translated(false, true),
    );
    for (topology, whole) in [
        (0, false),
        (1, true),
        (2, true),
        (3, false),
        (4, false),
        (19, true),
        (32, false),
    ] {
        let g = state_of(topology);
        let (unpacked, quad_unpacked) = if whole {
            (Unpacked, QuadMaskedUnpacked)
        } else {
            (Plain, QuadMasked)
        };
        assert_eq!(
            forms_for(&packs, Some(&plain), Some(&g), false),
            (unpacked, Some(unpacked)),
            "type {topology}"
        );
        assert_eq!(
            forms_for(&packs, Some(&plain), Some(&g), true),
            (unpacked, Some(quad_unpacked)),
            "type {topology}, quad"
        );
        assert_eq!(
            forms_for(&packs, Some(&replaced), Some(&g), false),
            (Unpacked, Some(Plain)),
            "type {topology}, replaced pixel"
        );
        assert_eq!(
            forms_for(&replaced, Some(&plain), Some(&g), false),
            (Plain, Some(Unpacked)),
            "type {topology}, replaced first stage"
        );
        assert_eq!(
            forms_for(&packs, None, Some(&g), false),
            (Plain, None),
            "type {topology}, no pixel"
        );
        assert_eq!(
            forms_for(&plain, Some(&plain), Some(&g), true),
            (Plain, Some(QuadMasked)),
            "type {topology}, nothing packed"
        );
    }
    assert_eq!(
        forms_for(&packs, Some(&plain), None, true),
        (Plain, Some(QuadMasked)),
        "no graphics state"
    );
}

/// On an AMD card the user data of both stages comes first, each stage's parameter its own;
/// a stage without user data has none and takes no place.
#[test]
fn user_data_goes_ahead_of_every_root_view() {
    use windows::Win32::Graphics::Direct3D12::*;
    let (vs, ps) = (D3D12_SHADER_VISIBILITY_VERTEX, D3D12_SHADER_VISIBILITY_PIXEL);
    let mut params = Vec::new();
    assert_eq!(super::user_data_first(&mut params, &[(12, vs), (20, ps)]), [Some((0, 12)), Some((1, 20))]);
    assert_eq!(params.len(), 2);
    for (param, (dwords, visibility)) in params.iter().zip([(12, vs), (20, ps)]) {
        assert_eq!(param.ParameterType, D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS);
        assert_eq!(param.ShaderVisibility, visibility);
        // SAFETY: the type above names the member.
        assert_eq!(unsafe { param.Anonymous.Constants.Num32BitValues }, dwords);
    }
    let mut params = Vec::new();
    assert_eq!(super::user_data_first(&mut params, &[(0, vs), (7, ps)]), [None, Some((0, 7))]);
    assert_eq!(params.len(), 1);
}

/// The stages a pipeline has keep their root access, and so does a geometry stage (added
/// after the root signature); every other is denied.
#[test]
fn only_the_stages_a_pipeline_has_not_are_denied_the_root() {
    use windows::Win32::Graphics::Direct3D12::*;
    let (vs, ms, ps) = (D3D12_SHADER_VISIBILITY_VERTEX, D3D12_SHADER_VISIBILITY_MESH, D3D12_SHADER_VISIBILITY_PIXEL);
    let never = D3D12_ROOT_SIGNATURE_FLAG_DENY_HULL_SHADER_ROOT_ACCESS
        | D3D12_ROOT_SIGNATURE_FLAG_DENY_DOMAIN_SHADER_ROOT_ACCESS
        | D3D12_ROOT_SIGNATURE_FLAG_DENY_AMPLIFICATION_SHADER_ROOT_ACCESS;
    let (no_vs, no_ms, no_ps) = (
        D3D12_ROOT_SIGNATURE_FLAG_DENY_VERTEX_SHADER_ROOT_ACCESS,
        D3D12_ROOT_SIGNATURE_FLAG_DENY_MESH_SHADER_ROOT_ACCESS,
        D3D12_ROOT_SIGNATURE_FLAG_DENY_PIXEL_SHADER_ROOT_ACCESS,
    );
    assert_eq!(super::denied_stages(&[vs, ps]), never | no_ms);
    assert_eq!(super::denied_stages(&[vs]), never | no_ms | no_ps);
    assert_eq!(super::denied_stages(&[ms, ps]), never | no_vs);
    assert_eq!(super::denied_stages(&[ms]), never | no_vs | no_ps);
    let geometry = D3D12_ROOT_SIGNATURE_FLAG_DENY_GEOMETRY_SHADER_ROOT_ACCESS;
    assert_eq!(super::denied_stages(&[vs]) & geometry, D3D12_ROOT_SIGNATURE_FLAG_NONE);
}

/// D3D12 takes both layouts of one pipeline's parameters, as two root signatures.
#[test]
fn the_amd_root_signature_serializes_and_differs() {
    use windows::Win32::Graphics::Direct3D12::*;
    let view = |visibility| D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                ShaderRegister: 1,
                RegisterSpace: super::ROOT_CBV_SPACE,
                Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
            },
        },
        ShaderVisibility: visibility,
    };
    let (vs, ps) = (D3D12_SHADER_VISIBILITY_VERTEX, D3D12_SHADER_VISIBILITY_PIXEL);
    let plain = [super::user_data_param(12, vs), view(vs), super::user_data_param(20, ps), view(ps)];
    let mut amd = Vec::new();
    super::user_data_first(&mut amd, &[(12, vs), (20, ps)]);
    amd.extend([view(vs), view(ps)]);
    let plain = super::serialized(&plain, &[], false, D3D12_ROOT_SIGNATURE_FLAG_NONE).expect("serialized");
    let amd = super::serialized(&amd, &[], false, super::denied_stages(&[vs, ps])).expect("serialized");
    assert_ne!(plain, amd);
}

/// A step of the console's 16-bit depth is 256 of the host's 24-bit ones; other formats keep theirs.
#[test]
fn a_16_bit_depth_bias_is_counted_in_24_bit_steps() {
    for (bias, host) in [(0, 0), (3, 768), (-5, -1280), (i32::MAX, i32::MAX), (i32::MIN, i32::MIN)] {
        assert_eq!(host_bias(DEPTH_16_STENCIL, bias, true), host);
        assert_eq!(host_bias(DEPTH_16_STENCIL, bias, false), bias);
        // D24_UNORM_S8_UINT, D16_UNORM, D32_FLOAT: hosted as they are.
        for same in [45, 55, 40] {
            assert_eq!(host_bias(same, bias, true), bias);
        }
    }
}

/// The stream gives the rasterizer state and the depth format in either order, and may give one again.
#[test]
fn the_depth_bias_follows_the_title_format_whatever_the_order() {
    #[repr(C)]
    struct Rasterizer {
        kind: u32,
        desc: D3D12_RASTERIZER_DESC,
    }
    let rasterizer = Rasterizer {
        kind: 10,
        desc: D3D12_RASTERIZER_DESC {
            DepthBias: 6,
            DepthBiasClamp: 0.25,
            SlopeScaledDepthBias: 2.0,
            ..Default::default()
        },
    };
    let format = |f: u32| [16u32, f];
    let wanted = if depth16_bias() { 6 * 256 } else { 6 };
    for rasterizer_first in [true, false] {
        let mut g = GraphicsState::default();
        let depth = format(DEPTH_16_STENCIL);
        // SAFETY: whole subobjects, each of the type its number says.
        unsafe {
            if rasterizer_first {
                assert!(g.read(10, (&raw const rasterizer).cast()));
            }
            assert!(g.read(16, depth.as_ptr().cast()));
            if !rasterizer_first {
                assert!(g.read(10, (&raw const rasterizer).cast()));
            }
        }
        assert_eq!(g.rasterizer.DepthBias, wanted);
        assert_eq!((g.rasterizer.DepthBiasClamp, g.rasterizer.SlopeScaledDepthBias), (0.25, 2.0));
        let other = format(45);
        // SAFETY: as above.
        assert!(unsafe { g.read(16, other.as_ptr().cast()) });
        assert_eq!(g.rasterizer.DepthBias, 6);
    }
}

/// `LEONIDA_MASKED_BLEND`: a colour target masked whole is written with what is there; every other target, and every
/// target with the switch off, is described as it was.
#[test]
fn a_target_masked_whole_is_written_with_what_is_there() {
    use super::{KEPT, host_blend_for};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
    // R16G16B16A16_FLOAT, R8G8B8A8_UNORM, R8_UINT, and a slot with no target.
    let mut targets = D3D12_RT_FORMAT_ARRAY { NumRenderTargets: 4, ..Default::default() };
    targets.RTFormats[..4].copy_from_slice(&[DXGI_FORMAT(10), DXGI_FORMAT(28), DXGI_FORMAT(62), DXGI_FORMAT(0)]);
    let same = |a: &D3D12_BLEND_DESC, b: &D3D12_BLEND_DESC| {
        let words = |d: &D3D12_BLEND_DESC| {
            d.RenderTarget.map(|t| {
                (t.BlendEnable.0, t.SrcBlend.0, t.DestBlend.0, t.BlendOp.0, t.SrcBlendAlpha.0, t.DestBlendAlpha.0, t.RenderTargetWriteMask)
            })
        };
        a.IndependentBlendEnable == b.IndependentBlendEnable && words(a) == words(b)
    };
    let mut title = GraphicsState::default().blend;
    title.RenderTarget[0].BlendEnable = true.into();
    title.RenderTarget[0].SrcBlend = D3D12_BLEND_SRC_ALPHA;
    // Written: nothing changes, whatever the card.
    for keeps in [false, true] {
        let mut written = title;
        written.IndependentBlendEnable = true.into();
        assert!(same(&host_blend_for(&written, &targets, keeps), &written));
    }
    // One description for all, masked: as it was without the switch (but for the integer target's blending), and with it
    // the two colour targets keep what they hold.
    title.RenderTarget[0].RenderTargetWriteMask = 0;
    let off = host_blend_for(&title, &targets, false);
    assert!(off.RenderTarget[..2].iter().all(|t| t.RenderTargetWriteMask == 0 && t.SrcBlend == D3D12_BLEND_SRC_ALPHA));
    let on = host_blend_for(&title, &targets, true);
    assert!(on.IndependentBlendEnable.as_bool());
    for target in &on.RenderTarget[..2] {
        assert_eq!((target.SrcBlend, target.DestBlend, target.RenderTargetWriteMask), (KEPT.SrcBlend, KEPT.DestBlend, 15));
        assert_eq!((target.SrcBlendAlpha, target.DestBlendAlpha, target.BlendEnable.0), (D3D12_BLEND_ZERO, D3D12_BLEND_ONE, 1));
    }
    assert_eq!((on.RenderTarget[2].BlendEnable.0, on.RenderTarget[2].RenderTargetWriteMask), (0, 0), "an integer target");
    assert_eq!(on.RenderTarget[3].RenderTargetWriteMask, 0, "no target");
    // One target of its own masked: it alone.
    title.IndependentBlendEnable = true.into();
    title.RenderTarget[0].RenderTargetWriteMask = 15;
    title.RenderTarget[1].RenderTargetWriteMask = 0;
    let on = host_blend_for(&title, &targets, true);
    assert_eq!((on.RenderTarget[0].SrcBlend, on.RenderTarget[1].SrcBlend), (D3D12_BLEND_SRC_ALPHA, D3D12_BLEND_ZERO));
}
