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

/// The code `bytes` as a description points at it.
fn bytecode(bytes: &[u8]) -> windows::Win32::Graphics::Direct3D12::D3D12_SHADER_BYTECODE {
    windows::Win32::Graphics::Direct3D12::D3D12_SHADER_BYTECODE {
        pShaderBytecode: bytes.as_ptr().cast(),
        BytecodeLength: bytes.len(),
    }
}

/// Leonida: a graphics description's prints take what its pointers point at, not where (the same
/// code elsewhere, another cached blob: the same prints), see a blend target's padding in the
/// raw print only, and change both with the code, an input element or the root signature.
#[test]
fn a_descriptions_prints_follow_what_is_handed_not_where() {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32B32_FLOAT;
    let (vs, ps) = (vec![1u8, 2, 3, 4], vec![5u8; 8]);
    let name = std::ffi::CString::new("POSITION").unwrap();
    let element = D3D12_INPUT_ELEMENT_DESC {
        SemanticName: windows::core::PCSTR(name.as_ptr().cast()),
        Format: DXGI_FORMAT_R32G32B32_FLOAT,
        ..Default::default()
    };
    let desc = |vs: &[u8], elements: &[D3D12_INPUT_ELEMENT_DESC]| {
        // SAFETY: plain data, every byte zero (no root signature).
        let mut d: D3D12_GRAPHICS_PIPELINE_STATE_DESC = unsafe { std::mem::zeroed() };
        d.VS = bytecode(vs);
        d.PS = bytecode(&ps);
        d.SampleMask = u32::MAX;
        d.InputLayout = D3D12_INPUT_LAYOUT_DESC {
            pInputElementDescs: elements.as_ptr(),
            NumElements: elements.len() as u32,
        };
        d
    };
    let handed = super::Handed {
        root: b"root bytes",
        samplers: 0,
    };
    // SAFETY (each `graphics_prints` below): the descriptions point at live data.
    let prints =
        |d: &D3D12_GRAPHICS_PIPELINE_STATE_DESC, h| unsafe { super::graphics_prints(d, h) };
    let (elements, elsewhere) = ([element], vs.clone());
    let a = prints(&desc(&vs, &elements), handed);
    let mut b = desc(&elsewhere, &elements);
    let blob = [9u8; 16];
    b.CachedPSO = D3D12_CACHED_PIPELINE_STATE {
        pCachedBlob: blob.as_ptr().cast(),
        CachedBlobSizeInBytes: blob.len(),
    };
    assert_eq!(prints(&b, handed), a);
    let mut padded = desc(&vs, &elements);
    let pad = std::mem::offset_of!(D3D12_RENDER_TARGET_BLEND_DESC, RenderTargetWriteMask) + 1;
    // SAFETY: a padding byte of the first blend target.
    unsafe {
        std::ptr::from_mut(&mut padded.BlendState.RenderTarget[0])
            .cast::<u8>()
            .add(pad)
            .write(0x77)
    };
    let p = prints(&padded, handed);
    assert_ne!(p.raw, a.raw);
    assert_eq!(p.canon, a.canon);
    let second = [D3D12_INPUT_ELEMENT_DESC {
        SemanticIndex: 1,
        ..element
    }];
    let other_root = super::Handed {
        root: b"other root",
        ..handed
    };
    for other in [
        prints(&desc(&[1, 2, 3, 5], &elements), handed),
        prints(&desc(&vs, &second), handed),
        prints(&desc(&vs, &elements), other_root),
    ] {
        assert_ne!(other.raw, a.raw);
        assert_ne!(other.canon, a.canon);
    }
    let sampled = super::Handed {
        samplers: 7,
        ..handed
    };
    assert_eq!(prints(&desc(&vs, &elements), sampled).samplers, 7);
}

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
