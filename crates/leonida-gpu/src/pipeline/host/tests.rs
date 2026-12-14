use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{E_ABORT, E_INVALIDARG};

use super::{Fallback, GraphicsState, with_rect_fallback};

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

/// A translated program for [`each_stage_runs_the_form_its_pipeline_needs`]: whether its
/// translation exports 16-bit pairs packed, and whether its code is a replacement's.
fn translated(packed_outputs: bool, replaced: bool) -> super::Translated {
    super::Translated {
        host: leonida_shader::emit::HostShader {
            stage: leonida_shader::HwStage::Vs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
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
/// stage's translations (the plain ones), whether it is a quad mask variant and whether it draws
/// rectangle lists: the first stage unpacked where the pixel is a replacement (its signature
/// declares the pairs unpacked) and the first stage packs; both unpacked (the pixel's quad mask
/// variant too) for rectangle lists whose first stage packs (the geometry stage's fourth corner
/// would copy a packed dword); else each as it is. A pipeline without a pixel program (the quad
/// mask stage made for it reads only the position) and a replaced first stage run theirs as they
/// are.
#[test]
fn each_stage_runs_the_form_its_pipeline_needs() {
    use super::super::Form::{Plain, QuadMasked, QuadMaskedUnpacked, Unpacked};
    use super::stage_forms;
    let t = translated;
    let (packs, plain, replaced, both) = (
        t(true, false),
        t(false, false),
        t(false, true),
        t(true, true),
    );
    // (first, pixel, quad, rectangles) -> (first's form, pixel's form)
    let cases = [
        (
            (&packs, Some(&replaced), false, false),
            (Unpacked, Some(Plain)),
        ),
        (
            (&packs, Some(&replaced), true, false),
            (Unpacked, Some(QuadMasked)),
        ),
        (
            (&packs, Some(&replaced), false, true),
            (Unpacked, Some(Plain)),
        ),
        ((&packs, Some(&plain), false, false), (Plain, Some(Plain))),
        (
            (&packs, Some(&plain), true, false),
            (Plain, Some(QuadMasked)),
        ),
        (
            (&packs, Some(&plain), false, true),
            (Unpacked, Some(Unpacked)),
        ),
        (
            (&packs, Some(&plain), true, true),
            (Unpacked, Some(QuadMaskedUnpacked)),
        ),
        ((&packs, None, false, true), (Plain, None)),
        ((&packs, None, true, false), (Plain, None)),
        (
            (&plain, Some(&replaced), false, false),
            (Plain, Some(Plain)),
        ),
        (
            (&plain, Some(&plain), true, true),
            (Plain, Some(QuadMasked)),
        ),
        ((&both, Some(&replaced), false, false), (Plain, Some(Plain))),
        ((&both, Some(&plain), false, true), (Plain, Some(Plain))),
    ];
    for ((first, pixel, quad, rects), want) in cases {
        let what = (
            first.host.packed_outputs,
            first.replaced,
            pixel.map(|p| p.replaced),
            quad,
            rects,
        );
        assert_eq!(stage_forms(first, pixel, quad, rects), want, "{what:?}");
    }
}

/// A graphics state whose topology is `topology` (the console's: 19 rectangle lists).
fn state_of(topology: i32) -> GraphicsState {
    GraphicsState {
        topology: windows::Win32::Graphics::Direct3D12::D3D12_PRIMITIVE_TOPOLOGY_TYPE(topology),
        ..Default::default()
    }
}

/// A pipeline's stages take their forms from its graphics state: one of rectangle lists (19)
/// whose first stage packs runs both stages unpacked (the quad mask variant's pixel too); one of
/// triangles, or without a graphics state, as the quad flag alone says.
#[test]
fn a_pipeline_of_rectangle_lists_runs_both_stages_unpacked() {
    use super::super::Form::{Plain, QuadMasked, QuadMaskedUnpacked, Unpacked};
    use super::forms_for;
    let (packs, plain) = (translated(true, false), translated(false, false));
    let (rects, triangles) = (state_of(19), state_of(3));
    assert_eq!(
        forms_for(&packs, Some(&plain), Some(&rects), false),
        (Unpacked, Some(Unpacked))
    );
    assert_eq!(
        forms_for(&packs, Some(&plain), Some(&rects), true),
        (Unpacked, Some(QuadMaskedUnpacked))
    );
    assert_eq!(
        forms_for(&packs, Some(&plain), Some(&triangles), false),
        (Plain, Some(Plain))
    );
    assert_eq!(
        forms_for(&packs, Some(&plain), Some(&triangles), true),
        (Plain, Some(QuadMasked))
    );
    assert_eq!(
        forms_for(&packs, Some(&plain), None, true),
        (Plain, Some(QuadMasked))
    );
    assert_eq!(
        forms_for(&plain, Some(&plain), Some(&rects), true),
        (Plain, Some(QuadMasked))
    );
}
