//! DLSS frame generation's bidirectional distortion field
//! (`kBufferTypeBidirectionalDistortionField`, Streamline), for a warp that
//! only turns the camera about its eye: then the two cameras' clip spaces map
//! onto each other at any depth, and no depth is read. Red and green: where
//! each texel of the shown picture was in the rendered one; blue and alpha:
//! the other way. Signed offsets in normalised UV, as Streamline's DLSS-G
//! guide (v2.14.16, sections 5.1 and 5.4) shows them.
//!
//! Adapted from skuza-oss/vodka (`framewarp/field.rs`, `926b76cb0`,
//! GPL-3.0-or-later), itself adapted from tomk134's `vodka-fw` fw4
//! (`02792df`, GPL-3.0-or-later).

use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::transition;
use crate::dlssfg::View;
use crate::host;

/// The field's state between uses (as tagged).
pub(crate) const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

const SOURCE: &str = r#"
cbuffer Turn : register(b0) {
    row_major float4x4 shown_to_rendered;
    row_major float4x4 rendered_to_shown;
    uint2 size;
    uint still;
    uint unused;
};
RWTexture2D<float4> field : register(u0);

float2 offset_to(float4 clip, float2 uv) { return (clip.xy / clip.w) * float2(0.5, -0.5) + 0.5 - uv; }

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    if (still != 0u) { field[id.xy] = 0.0; return; }
    float2 uv = (float2(id.xy) + 0.5) / float2(size);
    float4 clip = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    field[id.xy] = float4(offset_to(mul(clip, shown_to_rendered), uv), offset_to(mul(clip, rendered_to_shown), uv));
}
"#;

#[repr(C)]
struct Constants {
    shown_to_rendered: [f32; 16],
    rendered_to_shown: [f32; 16],
    size: [u32; 2],
    still: u32,
    unused: u32,
}

const WORDS: u32 = (size_of::<Constants>() / 4) as u32;

fn flat(m: &[[f64; 4]; 4]) -> [f32; 16] {
    std::array::from_fn(|i| m[i / 4][i % 4] as f32)
}

/// `from`'s clip space to `to`'s, if every corner of the screen lands in
/// front of `to` and within half floats: else none for the whole frame,
/// rather than texels that disagree.
fn projection(from: &View, to: &View) -> Option<[f32; 16]> {
    let m = flat(&from.clip_to_clip_of(to));
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    // w is affine over the screen; with w positive, x/w and y/w are at their
    // extremes at the corners too.
    for x in [-1.0_f32, 1.0] {
        for y in [-1.0_f32, 1.0] {
            let c = |i: usize| x * m[i] + y * m[i + 4] + m[i + 12];
            let w = c(3);
            if !w.is_finite() || w <= 1e-6 || [0, 1].into_iter().any(|i| (c(i) / w).abs() > 65504.0)
            {
                return None;
            }
        }
    }
    Some(m)
}

/// The constants of a turn from `rendered` to `shown`; none if the eye
/// moved, the projection changed or the vectors' scale is no number.
fn constants(
    rendered: &View,
    shown: &View,
    size: [u32; 2],
    vectors_scale: [f32; 2],
) -> Option<Constants> {
    if rendered.to_world[3] != shown.to_world[3]
        || rendered.to_clip != shown.to_clip
        || rendered.from_clip != shown.from_clip
        || !vectors_scale.into_iter().all(f32::is_normal)
    {
        return None;
    }
    Some(Constants {
        shown_to_rendered: projection(shown, rendered)?,
        rendered_to_shown: projection(rendered, shown)?,
        size,
        still: u32::from(rendered.to_world == shown.to_world),
        unused: 0,
    })
}

/// Half the window's size each way.
fn field_size(window: [u32; 2]) -> Option<[u32; 2]> {
    window
        .iter()
        .all(|n| (1..=D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION).contains(n))
        .then(|| window.map(|n| n.div_ceil(2)))
}

/// The field's texture, with its own descriptor and pass. Each list that
/// writes it keeps a clone of the whole until it has run
/// (`super::Presented::keep`), so dropping the one in use is always safe.
#[derive(Clone)]
pub(crate) struct Field {
    pub(crate) texture: ID3D12Resource,
    pub(crate) size: [u32; 2],
    heap: ID3D12DescriptorHeap,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

// SAFETY: COM objects, used under the presenter's lock.
unsafe impl Send for Field {}

impl Field {
    /// `slot` holds a field for a window of `window`, made again at another size.
    pub(crate) fn ensure(
        slot: &mut Option<Field>,
        device: &ID3D12Device,
        window: [u32; 2],
    ) -> Result<(), String> {
        let size = field_size(window).ok_or_else(|| format!("no window of {window:?}"))?;
        if slot.as_ref().is_none_or(|f| f.size != size) {
            *slot = Some(Field::new(device, size)?);
        }
        Ok(())
    }

    fn new(device: &ID3D12Device, size: [u32; 2]) -> Result<Field, String> {
        let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
            Format: FORMAT,
            ..Default::default()
        };
        // SAFETY: a query into a structure of its size.
        unsafe {
            device.CheckFeatureSupport(
                D3D12_FEATURE_FORMAT_SUPPORT,
                (&raw mut support).cast(),
                size_of_val(&support) as u32,
            )
        }
        .map_err(|e| format!("RGBA16F support: {e}"))?;
        let needed = D3D12_FORMAT_SUPPORT1_TEXTURE2D
            | D3D12_FORMAT_SUPPORT1_SHADER_LOAD
            | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE
            | D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW;
        if !support.Support1.contains(needed)
            || !support
                .Support2
                .contains(D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE)
        {
            return Err("RGBA16F cannot be sampled or stored typed".into());
        }
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            ..Default::default()
        };
        let table = D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: &range,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let root = host::root_signature_from_params(
            device,
            &[host::root_param_constants(0, WORDS), table],
        )
        .map_err(|e| format!("root signature: {e}"))?;
        let code =
            host::compile(SOURCE, s!("main"), s!("cs_5_1")).map_err(|e| format!("shader: {e}"))?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        };
        // SAFETY: the bytecode and root live through the call.
        let pipeline = unsafe { device.CreateComputePipelineState(&desc) };
        drop(ManuallyDrop::into_inner(desc.pRootSignature));
        let pipeline = pipeline.map_err(|e| format!("pipeline: {e}"))?;
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let texture =
            crate::dlssfg::texture(&desc, REST).ok_or_else(|| format!("no texture of {size:?}"))?;
        // SAFETY: a private shader-visible heap; its one view, of our texture,
        // is written here only.
        unsafe {
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .map_err(|e| format!("descriptor heap: {e}"))?;
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: FORMAT,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV::default(),
                },
            };
            device.CreateUnorderedAccessView(
                &texture,
                None,
                Some(&uav),
                heap.GetCPUDescriptorHandleForHeapStart(),
            );
            Ok(Field {
                texture,
                size,
                heap,
                root,
                pipeline,
            })
        }
    }

    /// Records the field of the turn from `rendered` to `shown`; false (and
    /// nothing recorded) where it is no pure turn: then no field is tagged.
    pub(crate) fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        rendered: &View,
        shown: &View,
        vectors_scale: [f32; 2],
    ) -> bool {
        let Some(cb) = constants(rendered, shown, self.size, vectors_scale) else {
            return false;
        };
        let written = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        // SAFETY: an open list, our live objects; the constants are copied;
        // the texture goes back to its state of rest.
        unsafe {
            list.ResourceBarrier(&[transition(&self.texture, REST, written)]);
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetComputeRoot32BitConstants(0, WORDS, (&raw const cb).cast(), 0);
            list.SetComputeRootDescriptorTable(1, self.heap.GetGPUDescriptorHandleForHeapStart());
            list.SetPipelineState(&self.pipeline);
            list.Dispatch(self.size[0].div_ceil(8), self.size[1].div_ceil(8), 1);
            list.ResourceBarrier(&[transition(&self.texture, written, REST)]);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framewarp::predict::tests::test_view;

    const POSITION: [f64; 3] = [4200.0, -3000.0, 23.0];
    const SIZE: [u32; 2] = [33, 19];
    const SCALE: [f32; 2] = [1.0 / 1920.0, -1.0 / 1080.0];

    /// Without the shader's matrices: a ray from `from`'s axes, projected
    /// on `to`'s.
    fn project(from: &View, to: &View, [u, v]: [f64; 2]) -> [f64; 2] {
        let x = (u * 2.0 - 1.0) / from.to_clip[0][0];
        let y = (1.0 - v * 2.0) / from.to_clip[1][1];
        let ray = [0, 1, 2]
            .map(|i| x * from.to_world[0][i] + y * from.to_world[1][i] - from.to_world[2][i]);
        let along = |a: usize| (0..3).map(|i| ray[i] * to.to_world[a][i]).sum::<f64>();
        let w = -along(2);
        [
            0.5 + 0.5 * along(0) * to.to_clip[0][0] / w,
            0.5 - 0.5 * along(1) * to.to_clip[1][1] / w,
        ]
    }

    #[test]
    fn a_turn_maps_both_ways_in_normalised_uv() {
        let view = test_view(POSITION, 0.0, 0.0);
        let shown = test_view(POSITION, 0.019, 0.011);
        let cb = constants(&view, &shown, SIZE, SCALE).unwrap();
        assert_eq!(cb.still, 0);
        let map = |m: &[f32; 16], [u, v]: [f64; 2]| {
            let c = |i: usize| {
                (2.0 * u - 1.0) * f64::from(m[i])
                    + (1.0 - 2.0 * v) * f64::from(m[i + 4])
                    + f64::from(m[i + 12])
            };
            [0.5 + 0.5 * c(0) / c(3), 0.5 - 0.5 * c(1) / c(3)]
        };
        for uv in [[0.0, 0.0], [0.5, 0.5], [0.95, 0.07], [1.0, 1.0]] {
            let source = map(&cb.shown_to_rendered, uv);
            let there = map(&cb.rendered_to_shown, uv);
            let back = map(&cb.rendered_to_shown, source);
            for i in 0..2 {
                assert!((source[i] - project(&shown, &view, uv)[i]).abs() < 1e-6);
                assert!((there[i] - project(&view, &shown, uv)[i]).abs() < 1e-6);
                assert!((back[i] - uv[i]).abs() < 1e-6);
            }
        }
        let [u, v] = map(&cb.shown_to_rendered, [0.5, 0.5]);
        assert!(u > 0.5 && v < 0.5);
        assert_eq!(constants(&view, &view, SIZE, SCALE).unwrap().still, 1);
    }

    #[test]
    fn a_move_a_new_projection_an_odd_scale_or_a_pole_give_no_field() {
        let view = test_view(POSITION, 0.0, 0.0);
        let refused = |shown: &View| constants(&view, shown, SIZE, SCALE).is_none();
        let mut shown = view;
        shown.to_world[3][0] += 0.001;
        assert!(refused(&shown));
        let mut shown = view;
        shown.to_clip[0][0] *= 1.1;
        assert!(refused(&shown));
        let mut shown = view;
        shown.from_world[0][0] = f64::NAN;
        assert!(refused(&shown));
        assert!(refused(&test_view(POSITION, 1.5, 0.0)));
        for bad in [0.0, f32::NAN, f32::INFINITY] {
            assert!(constants(&view, &view, SIZE, [1.0, bad]).is_none());
        }
    }

    #[test]
    fn the_fields_size_and_constants_layout() {
        assert_eq!(field_size([65, 37]), Some(SIZE));
        assert_eq!(field_size([1, 1]), Some([1, 1]));
        assert_eq!(field_size([1920, 1080]), Some([960, 540]));
        assert_eq!(field_size([0, 2]), None);
        assert_eq!(field_size([u32::MAX, 2]), None);
        assert_eq!(WORDS, 36);
        assert_eq!(std::mem::offset_of!(Constants, size), 128);
        assert_eq!(std::mem::offset_of!(Constants, still), 136);
    }

    #[test]
    fn the_field_shader_compiles() {
        host::compile(SOURCE, s!("main"), s!("cs_5_1")).expect("the field's shader");
    }
}
