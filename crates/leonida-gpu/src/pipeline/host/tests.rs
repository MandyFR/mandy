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

/// Leonida: the prints of what each kind of making hands the driver (`super::graphics_prints`
/// and the others): a change to any part they hash changes both prints; the same content behind
/// another pointer, another root signature pointer or another cached blob changes neither.
mod prints {
    use std::ffi::{CString, c_void};

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::core::PCSTR;

    use super::super::{
        DepthBoundsStream, DepthBoundsStreamGs, GraphicsState, Handed, MeshStream, Sub,
        compute_prints, depth_bounds_gs_prints, depth_bounds_prints, depth_bounds_stream,
        graphics_prints, mesh_prints, mesh_stream,
    };
    use crate::pipeline::blobs::Prints;

    const HANDED: Handed<'static> = Handed {
        root: b"root bytes",
        samplers: 0,
    };
    const OTHER_ROOT: Handed<'static> = Handed {
        root: b"other root",
        samplers: 0,
    };

    /// A root signature's address, never followed.
    fn root_at(at: usize) -> *mut c_void {
        std::ptr::without_provenance_mut(at)
    }

    /// The code `bytes` as a description points at it.
    fn code(bytes: &[u8]) -> D3D12_SHADER_BYTECODE {
        D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes.as_ptr().cast(),
            BytecodeLength: bytes.len(),
        }
    }

    /// An input element named `name`.
    fn element(name: &CString, index: u32) -> D3D12_INPUT_ELEMENT_DESC {
        D3D12_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(name.as_ptr().cast()),
            SemanticIndex: index,
            Format: DXGI_FORMAT_R32G32B32_FLOAT,
            ..Default::default()
        }
    }

    /// Points the pointer-sized `field` at `at` (never followed).
    fn point<T>(field: &mut T, at: usize) {
        assert_eq!(size_of::<T>(), size_of::<usize>());
        // SAFETY: a pointer-sized field, written as an address and never used as one.
        unsafe {
            std::ptr::from_mut(field)
                .cast::<usize>()
                .write_unaligned(at)
        };
    }

    /// Each of `changed` differs from `base` in both prints; each of `moved` equals it.
    fn check(base: Prints, changed: &[(&str, Prints)], moved: &[(&str, Prints)]) {
        for (what, p) in changed {
            assert_ne!(p.raw, base.raw, "{what}: raw");
            assert_ne!(p.canon, base.canon, "{what}: canon");
        }
        for (what, p) in moved {
            assert_eq!(*p, base, "{what}");
        }
    }

    /// What the descriptions below point at: code, the same code elsewhere, other code, and the
    /// names of input elements (the second the same as the first, elsewhere).
    struct Pointed {
        vs: Vec<u8>,
        ps: Vec<u8>,
        elsewhere: Vec<u8>,
        other: Vec<u8>,
        names: [CString; 3],
    }

    impl Pointed {
        fn new() -> Pointed {
            Pointed {
                vs: vec![1, 2, 3, 4],
                ps: vec![5; 8],
                elsewhere: vec![1, 2, 3, 4],
                other: vec![9; 3],
                names: ["POSITION", "POSITION", "NORMAL"].map(|n| CString::new(n).unwrap()),
            }
        }

        /// Input elements: the base one, the same with its name elsewhere, another index,
        /// another name.
        fn elements(&self) -> [[D3D12_INPUT_ELEMENT_DESC; 1]; 4] {
            [
                [element(&self.names[0], 0)],
                [element(&self.names[1], 0)],
                [element(&self.names[0], 1)],
                [element(&self.names[2], 0)],
            ]
        }

        /// A graphics description of `vs` and `ps` with `elements`, every other byte zero.
        fn graphics(
            &self,
            elements: &[D3D12_INPUT_ELEMENT_DESC],
        ) -> D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: plain data, every byte zero (no root signature).
            let mut d: D3D12_GRAPHICS_PIPELINE_STATE_DESC = unsafe { std::mem::zeroed() };
            d.VS = code(&self.vs);
            d.PS = code(&self.ps);
            d.SampleMask = u32::MAX;
            d.InputLayout = D3D12_INPUT_LAYOUT_DESC {
                pInputElementDescs: elements.as_ptr(),
                NumElements: elements.len() as u32,
            };
            d.NumRenderTargets = 1;
            d.RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
            d.SampleDesc.Count = 1;
            d
        }
    }

    #[test]
    fn a_graphics_descriptions_prints_follow_each_part_and_not_where_it_points() {
        let p = Pointed::new();
        let [elements, elsewhere, indexed, renamed] = p.elements();
        type Desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC;
        let print = |change: &dyn Fn(&mut Desc), handed: Handed| {
            let mut d = p.graphics(&elements);
            change(&mut d);
            // SAFETY: the description points at live code and elements.
            unsafe { graphics_prints(&d, handed) }
        };
        let with = |change: &dyn Fn(&mut Desc)| print(change, HANDED);
        let base = with(&|_| {});
        let other = &p.other;
        check(
            base,
            &[
                ("VS", with(&|d| d.VS = code(other))),
                ("PS", with(&|d| d.PS = code(other))),
                ("DS", with(&|d| d.DS = code(other))),
                ("HS", with(&|d| d.HS = code(other))),
                ("GS", with(&|d| d.GS = code(other))),
                (
                    "stream output",
                    with(&|d| d.StreamOutput.RasterizedStream = 1),
                ),
                (
                    "blend",
                    with(&|d| d.BlendState.RenderTarget[1].BlendEnable = true.into()),
                ),
                ("sample mask", with(&|d| d.SampleMask = 0xf)),
                (
                    "rasterizer",
                    with(&|d| d.RasterizerState.CullMode = D3D12_CULL_MODE_FRONT),
                ),
                (
                    "depth-stencil",
                    with(&|d| d.DepthStencilState.DepthFunc = D3D12_COMPARISON_FUNC_LESS),
                ),
                (
                    "input index",
                    with(&|d| d.InputLayout.pInputElementDescs = indexed.as_ptr()),
                ),
                (
                    "input name",
                    with(&|d| d.InputLayout.pInputElementDescs = renamed.as_ptr()),
                ),
                ("input count", with(&|d| d.InputLayout.NumElements = 0)),
                (
                    "strip cut",
                    with(&|d| d.IBStripCutValue = D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_0xFFFF),
                ),
                (
                    "topology",
                    with(&|d| d.PrimitiveTopologyType = D3D12_PRIMITIVE_TOPOLOGY_TYPE_LINE),
                ),
                ("target count", with(&|d| d.NumRenderTargets = 2)),
                (
                    "target formats",
                    with(&|d| d.RTVFormats[1] = DXGI_FORMAT_R16G16B16A16_FLOAT),
                ),
                (
                    "depth format",
                    with(&|d| d.DSVFormat = DXGI_FORMAT_D32_FLOAT),
                ),
                ("samples", with(&|d| d.SampleDesc.Count = 4)),
                ("node mask", with(&|d| d.NodeMask = 1)),
                (
                    "flags",
                    with(&|d| d.Flags = D3D12_PIPELINE_STATE_FLAG_TOOL_DEBUG),
                ),
                ("root bytes", print(&|_| {}, OTHER_ROOT)),
            ],
            &[
                ("code elsewhere", with(&|d| d.VS = code(&p.elsewhere))),
                (
                    "elements elsewhere",
                    with(&|d| d.InputLayout.pInputElementDescs = elsewhere.as_ptr()),
                ),
                (
                    "root signature pointer",
                    with(&|d| point(&mut d.pRootSignature, 0x1000)),
                ),
                (
                    "cached blob",
                    with(&|d| {
                        d.CachedPSO = D3D12_CACHED_PIPELINE_STATE {
                            pCachedBlob: other.as_ptr().cast(),
                            CachedBlobSizeInBytes: other.len(),
                        }
                    }),
                ),
            ],
        );
        // A blend target's padding: the raw print only.
        let pad = std::mem::offset_of!(D3D12_RENDER_TARGET_BLEND_DESC, RenderTargetWriteMask) + 1;
        let padded = with(&|d| {
            let target = std::ptr::from_mut(&mut d.BlendState.RenderTarget[0]).cast::<u8>();
            // SAFETY: a padding byte of the first blend target.
            unsafe { target.add(pad).write(0x77) }
        });
        assert_ne!(padded.raw, base.raw);
        assert_eq!(padded.canon, base.canon);
        let sampled = Handed {
            samplers: 7,
            ..HANDED
        };
        assert_eq!(print(&|_| {}, sampled).samplers, 7);
    }

    #[test]
    fn a_compute_descriptions_prints_follow_each_part_and_not_where_it_points() {
        let p = Pointed::new();
        type Desc = D3D12_COMPUTE_PIPELINE_STATE_DESC;
        let print = |change: &dyn Fn(&mut Desc), handed: Handed| {
            // SAFETY: plain data, every byte zero (no root signature).
            let mut d: Desc = unsafe { std::mem::zeroed() };
            d.CS = code(&p.vs);
            change(&mut d);
            // SAFETY: the description points at live code.
            unsafe { compute_prints(&d, handed) }
        };
        let with = |change: &dyn Fn(&mut Desc)| print(change, HANDED);
        let base = with(&|_| {});
        let other = &p.other;
        check(
            base,
            &[
                ("CS", with(&|d| d.CS = code(other))),
                ("node mask", with(&|d| d.NodeMask = 1)),
                (
                    "flags",
                    with(&|d| d.Flags = D3D12_PIPELINE_STATE_FLAG_TOOL_DEBUG),
                ),
                ("root bytes", print(&|_| {}, OTHER_ROOT)),
            ],
            &[
                ("code elsewhere", with(&|d| d.CS = code(&p.elsewhere))),
                (
                    "root signature pointer",
                    with(&|d| point(&mut d.pRootSignature, 0x1000)),
                ),
                (
                    "cached blob",
                    with(&|d| {
                        d.CachedPSO = D3D12_CACHED_PIPELINE_STATE {
                            pCachedBlob: other.as_ptr().cast(),
                            CachedBlobSizeInBytes: other.len(),
                        }
                    }),
                ),
            ],
        );
    }

    #[test]
    fn a_depth_bounds_streams_prints_follow_each_part_and_not_where_it_points() {
        let p = Pointed::new();
        let [elements, elsewhere, indexed, _] = p.elements();
        let depth = D3D12_DEPTH_STENCIL_DESC1 {
            DepthBoundsTestEnable: true.into(),
            ..Default::default()
        };
        let stream = || depth_bounds_stream(root_at(0x1000), &p.graphics(&elements), depth);
        let print = |change: &dyn Fn(&mut DepthBoundsStream), handed: Handed| {
            let mut s = stream();
            change(&mut s);
            // SAFETY: the stream points at live code and elements.
            unsafe { depth_bounds_prints(&s, handed) }
        };
        let with = |change: &dyn Fn(&mut DepthBoundsStream)| print(change, HANDED);
        let base = with(&|_| {});
        let other = &p.other;
        check(
            base,
            &[
                ("VS", with(&|s| s.vs.1 = code(other))),
                ("PS", with(&|s| s.ps.1 = code(other))),
                (
                    "blend",
                    with(&|s| s.blend.1.RenderTarget[1].BlendEnable = true.into()),
                ),
                ("sample mask", with(&|s| s.mask.1 = 0xf)),
                (
                    "rasterizer",
                    with(&|s| s.raster.1.CullMode = D3D12_CULL_MODE_FRONT),
                ),
                (
                    "depth-stencil",
                    with(&|s| s.depth.1.DepthBoundsTestEnable = false.into()),
                ),
                (
                    "input",
                    with(&|s| s.input.1.pInputElementDescs = indexed.as_ptr()),
                ),
                (
                    "strip cut",
                    with(&|s| s.strip_cut.1 = D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_0xFFFF),
                ),
                (
                    "topology",
                    with(&|s| s.topology.1 = D3D12_PRIMITIVE_TOPOLOGY_TYPE_LINE),
                ),
                (
                    "target formats",
                    with(&|s| s.targets.1.RTFormats[1] = DXGI_FORMAT_R16G16B16A16_FLOAT),
                ),
                ("target count", with(&|s| s.targets.1.NumRenderTargets = 2)),
                ("depth format", with(&|s| s.dsv.1 = DXGI_FORMAT_D32_FLOAT)),
                ("samples", with(&|s| s.samples.1.Count = 4)),
                ("root bytes", print(&|_| {}, OTHER_ROOT)),
            ],
            &[
                (
                    "root signature pointer",
                    with(&|s| s.root.1 = root_at(0x2000)),
                ),
                ("code elsewhere", with(&|s| s.vs.1 = code(&p.elsewhere))),
                (
                    "elements elsewhere",
                    with(&|s| s.input.1.pInputElementDescs = elsewhere.as_ptr()),
                ),
            ],
        );
        // With the geometry stage: its code as well.
        let with_gs = |gs: &[u8], change: &dyn Fn(&mut DepthBoundsStream)| {
            let mut base = stream();
            change(&mut base);
            let s = DepthBoundsStreamGs {
                base,
                gs: Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_GS, code(gs)),
            };
            // SAFETY: the stream points at live code and elements.
            unsafe { depth_bounds_gs_prints(&s, HANDED) }
        };
        let gs = with_gs(&p.vs, &|_| {});
        assert_ne!(gs, base);
        check(
            gs,
            &[
                ("GS", with_gs(other, &|_| {})),
                ("PS", with_gs(&p.vs, &|s| s.ps.1 = code(other))),
                (
                    "depth-stencil",
                    with_gs(&p.vs, &|s| s.depth.1.DepthFunc = D3D12_COMPARISON_FUNC_LESS),
                ),
            ],
            &[
                ("GS elsewhere", with_gs(&p.elsewhere, &|_| {})),
                (
                    "root signature pointer",
                    with_gs(&p.vs, &|s| s.root.1 = root_at(0x2000)),
                ),
            ],
        );
    }

    #[test]
    fn a_mesh_streams_prints_follow_each_part_and_not_where_it_points() {
        let p = Pointed::new();
        let g = GraphicsState::default();
        type Stream = MeshStream<D3D12_DEPTH_STENCIL_DESC>;
        let print = |change: &dyn Fn(&mut Stream), handed: Handed| {
            let depth = Sub(D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL, g.depth);
            let mut s = mesh_stream(
                root_at(0x1000),
                [code(&p.vs), code(&p.ps)],
                &g,
                u32::MAX,
                depth,
            );
            change(&mut s);
            // SAFETY: the stream points at live code.
            unsafe { mesh_prints(&s, handed) }
        };
        let with = |change: &dyn Fn(&mut Stream)| print(change, HANDED);
        let base = with(&|_| {});
        let other = &p.other;
        check(
            base,
            &[
                ("MS", with(&|s| s.ms.1 = code(other))),
                ("PS", with(&|s| s.ps.1 = code(other))),
                (
                    "blend",
                    with(&|s| s.blend.1.RenderTarget[1].BlendEnable = true.into()),
                ),
                ("sample mask", with(&|s| s.mask.1 = 0xf)),
                (
                    "rasterizer",
                    with(&|s| s.raster.1.CullMode = D3D12_CULL_MODE_FRONT),
                ),
                (
                    "depth-stencil",
                    with(&|s| s.depth.1.DepthFunc = D3D12_COMPARISON_FUNC_GREATER),
                ),
                (
                    "target formats",
                    with(&|s| s.targets.1.RTFormats[1] = DXGI_FORMAT_R16G16B16A16_FLOAT),
                ),
                ("depth format", with(&|s| s.dsv.1 = DXGI_FORMAT_D32_FLOAT)),
                ("samples", with(&|s| s.samples.1.Count = 4)),
                (
                    "topology",
                    with(&|s| s.topology.1 = D3D12_PRIMITIVE_TOPOLOGY_TYPE_LINE),
                ),
                ("root bytes", print(&|_| {}, OTHER_ROOT)),
            ],
            &[
                (
                    "root signature pointer",
                    with(&|s| s.root.1 = root_at(0x2000)),
                ),
                ("code elsewhere", with(&|s| s.ms.1 = code(&p.elsewhere))),
            ],
        );
        // With the depth bounds test: the other depth-stencil subobject.
        let bounds = mesh_stream(
            root_at(0x1000),
            [code(&p.vs), code(&p.ps)],
            &g,
            u32::MAX,
            Sub(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL1,
                g.depth1(),
            ),
        );
        // SAFETY: the stream points at live code.
        assert_ne!(unsafe { mesh_prints(&bounds, HANDED) }, base);
    }
}
