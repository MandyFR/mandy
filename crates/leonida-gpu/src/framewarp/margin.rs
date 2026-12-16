//! Mirrored borders around the picture and its depth before the warp, cut
//! away after it: where a turn uncovers an edge, NGX samples a reflection of
//! the picture instead of repeating its last row. It cannot show what lies
//! outside the camera's view.
//!
//! Adapted from skuza-oss/vodka (`framewarp/margin.rs`, `926b76cb0`,
//! GPL-3.0-or-later), itself adapted from tomk134's `vodka-fw` patch
//! (`02792df`, GPL-3.0-or-later).

use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::{Latewarp, WarpFrameInputs, transition};
use crate::dlssfg::View;
use crate::host::Host;

const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
const WRITE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
/// Descriptor ranges, each kept until the list that used it has run.
const SLOTS: usize = 8;
const VIEWS: u32 = 4;
const DEPTH: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;

/// b0: the picture's and the depth's sizes and margins; t0/t1 in, u0/u1 out.
const SHADER: &str = r#"
cbuffer Sizes : register(b0) { int2 picture_size; int2 depth_size; int2 picture_pad; int2 depth_pad; };
Texture2D<float4> picture_in : register(t0);
Texture2D<float> depth_in : register(t1);
RWTexture2D<float4> picture_out : register(u0);
RWTexture2D<float> depth_out : register(u1);

// One reflection each side: a margin is never wider than the picture.
int2 reflect_into(int2 p, int2 size) { return min(max(p, -1 - p), 2 * size - 1 - p); }

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    int2 p = int2(id.xy);
    if (all(p < picture_size + 2 * picture_pad))
        picture_out[p] = picture_in.Load(int3(reflect_into(p - picture_pad, picture_size), 0));
    if (all(p < depth_size + 2 * depth_pad))
        depth_out[p] = depth_in.Load(int3(reflect_into(p - depth_pad, depth_size), 0));
}
"#;

/// The sizes and formats one set of our textures is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    size: [u32; 2],
    depth: [u32; 2],
    pad: u32,
    depth_pad: [u32; 2],
    format: DXGI_FORMAT,
    depth_srv: DXGI_FORMAT,
}

impl Layout {
    /// For a picture `color`, a depth texture `depth` of which `render` is
    /// used, an output `output` and `pad` pixels of margin a side; none where
    /// the textures cannot be read so or the margins would not fit.
    pub(super) fn new(
        color: &D3D12_RESOURCE_DESC,
        depth: &D3D12_RESOURCE_DESC,
        output: &D3D12_RESOURCE_DESC,
        render: [u32; 2],
        pad: u32,
    ) -> Option<Layout> {
        let plain = |d: &D3D12_RESOURCE_DESC| {
            d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
                && d.DepthOrArraySize == 1
                && d.SampleDesc.Count == 1
                && d.MipLevels == 1
        };
        let readable =
            |d: &D3D12_RESOURCE_DESC| !d.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE);
        if !(1..=256).contains(&pad)
            || !(plain(color) && plain(depth) && plain(output))
            || !(readable(color) && readable(depth))
            || !output
                .Flags
                .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
            || (color.Width, color.Height) != (output.Width, output.Height)
            || u64::from(render[0]) > depth.Width
            || render[1] > depth.Height
        {
            return None;
        }
        // Read as stored: an sRGB view would decode before the plain store.
        let format = match color.Format {
            DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM => {
                DXGI_FORMAT_R8G8B8A8_UNORM
            }
            DXGI_FORMAT_B8G8R8A8_TYPELESS | DXGI_FORMAT_B8G8R8A8_UNORM => {
                DXGI_FORMAT_B8G8R8A8_UNORM
            }
            DXGI_FORMAT_R10G10B10A2_TYPELESS | DXGI_FORMAT_R10G10B10A2_UNORM => {
                DXGI_FORMAT_R10G10B10A2_UNORM
            }
            DXGI_FORMAT_R16G16B16A16_TYPELESS | DXGI_FORMAT_R16G16B16A16_FLOAT => {
                DXGI_FORMAT_R16G16B16A16_FLOAT
            }
            _ => return None,
        };
        if format != output.Format {
            return None;
        }
        // The depth plane of a typeless depth texture; a typed depth format
        // has no shader view.
        let depth_srv = match depth.Format {
            DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT => DEPTH,
            DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_R16_UNORM => DXGI_FORMAT_R16_UNORM,
            DXGI_FORMAT_R24G8_TYPELESS => DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            DXGI_FORMAT_R32G8X24_TYPELESS => DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
            _ => return None,
        };
        let size = [u32::try_from(color.Width).ok()?, color.Height];
        let most = D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION;
        let mut depth_pad = [0; 2];
        for i in 0..2 {
            if size[i] < pad || size[i] > most - 2 * pad || !(1..=most).contains(&render[i]) {
                return None;
            }
            // Each axis scaled on its own, to the nearest depth texel.
            let n = (pad * render[i] + size[i] / 2) / size[i];
            if n == 0 || n > render[i] || render[i] + 2 * n > most {
                return None;
            }
            depth_pad[i] = n;
        }
        let layout = Layout {
            size,
            depth: render,
            pad,
            depth_pad,
            format,
            depth_srv,
        };
        let texels = |[w, h]: [u32; 2]| u64::from(w) * u64::from(h);
        let bytes = if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            8
        } else {
            4
        };
        let total = 2 * bytes * texels(layout.wide()) + 4 * texels(layout.wide_depth());
        // A legal but huge texture is not worth a quarter gigabyte.
        (total <= 256 << 20).then_some(layout)
    }

    pub(super) fn wide(self) -> [u32; 2] {
        self.size.map(|n| n + 2 * self.pad)
    }

    pub(super) fn wide_depth(self) -> [u32; 2] {
        [0, 1].map(|i| self.depth[i] + 2 * self.depth_pad[i])
    }

    fn constants(self) -> [u32; 8] {
        let ([w, h], [dw, dh], [dx, dy]) = (self.size, self.depth, self.depth_pad);
        [w, h, dw, dh, self.pad, self.pad, dx, dy]
    }

    fn crop(self) -> D3D12_BOX {
        D3D12_BOX {
            left: self.pad,
            top: self.pad,
            front: 0,
            right: self.pad + self.size[0],
            bottom: self.pad + self.size[1],
            back: 1,
        }
    }

    /// `view` with a projection that sees the margins too. Vectors are rows:
    /// the projection's columns are scaled and its inverse's rows.
    pub(super) fn camera(self, view: &View) -> View {
        let mut wide = *view;
        for i in 0..2 {
            let scale = f64::from(self.size[i]) / f64::from(self.wide()[i]);
            for j in 0..4 {
                wide.to_clip[j][i] *= scale;
                wide.from_clip[i][j] /= scale;
            }
        }
        wide
    }
}

/// The mirror pass: its root, pipeline and descriptor heap.
struct Pass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    heap: ID3D12DescriptorHeap,
    /// One share each; a range is free when only this one is left.
    slots: [Arc<()>; SLOTS],
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 2,
            OffsetInDescriptorsFromTableStart: at,
            ..Default::default()
        };
        let ranges = [
            range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0),
            range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 2),
        ];
        let table = D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: ranges.len() as u32,
                    pDescriptorRanges: ranges.as_ptr(),
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let root = crate::host::root_signature_from_params(
            device,
            &[crate::host::root_param_constants(0, 8), table],
        )?;
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1"))?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        };
        // SAFETY: the bytecode and root live through the call.
        let pipeline = unsafe { device.CreateComputePipelineState(&desc) };
        drop(std::mem::ManuallyDrop::into_inner(desc.pRootSignature));
        // SAFETY: a plain shader-visible heap.
        let heap = unsafe {
            device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: SLOTS as u32 * VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        }?;
        Ok(Pass {
            root,
            pipeline: pipeline?,
            heap,
            slots: std::array::from_fn(|_| Arc::new(())),
        })
    }

    /// Records the mirror of `color` and `depth` into `targets`, with range
    /// `slot` (held by the caller until the list has run).
    fn dispatch(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        slot: usize,
        color: &ID3D12Resource,
        depth: &ID3D12Resource,
        targets: &Targets,
    ) {
        let layout = targets.layout;
        let constants = layout.constants();
        let [x, y] = [0, 1].map(|i| layout.wide()[i].max(layout.wide_depth()[i]).div_ceil(8));
        // SAFETY: the range is ours alone until the list has run; both inputs
        // are in READ; only our two textures change state, and go back.
        unsafe {
            let step =
                device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
            let offset = slot as u32 * VIEWS * step;
            let cpu = |i: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: self.heap.GetCPUDescriptorHandleForHeapStart().ptr
                    + (offset + i * step) as usize,
            };
            let gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
                ptr: self.heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(offset),
            };
            for (i, from, to, format) in [
                (0, color, &targets.color, layout.format),
                (1, depth, &targets.depth, layout.depth_srv),
            ] {
                let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_SRV {
                            MipLevels: 1,
                            ..Default::default()
                        },
                    },
                };
                device.CreateShaderResourceView(from, Some(&srv), cpu(i));
                // Ours: typed, one level.
                device.CreateUnorderedAccessView(to, None, None, cpu(i + 2));
            }
            list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstants(0, 8, constants.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(1, gpu);
            let both = |from, to| {
                [
                    transition(&targets.color, from, to),
                    transition(&targets.depth, from, to),
                ]
            };
            list.ResourceBarrier(&both(READ, WRITE));
            list.Dispatch(x, y, 1);
            list.ResourceBarrier(&both(WRITE, READ));
        }
    }
}

/// Our wide picture, depth and output for one layout, and the NGX feature
/// made at the wide size.
struct Targets {
    layout: Layout,
    ngx: Mutex<Latewarp>,
    color: ID3D12Resource,
    depth: ID3D12Resource,
    out: ID3D12Resource,
}

impl Targets {
    fn new(device: &ID3D12Device, layout: Layout) -> Option<Targets> {
        for (format, written) in [
            (layout.format, true),
            (layout.depth_srv, false),
            (DEPTH, true),
        ] {
            let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
                Format: format,
                ..Default::default()
            };
            // SAFETY: a query into a structure of its size.
            unsafe {
                device
                    .CheckFeatureSupport(
                        D3D12_FEATURE_FORMAT_SUPPORT,
                        (&raw mut support).cast(),
                        size_of_val(&support) as u32,
                    )
                    .ok()?;
            }
            let mut needed = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_SHADER_LOAD;
            if written {
                needed |= D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW
                    | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE;
                if !support
                    .Support2
                    .contains(D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE)
                {
                    return None;
                }
            }
            if !support.Support1.contains(needed) {
                return None;
            }
        }
        let texture = |[width, height]: [u32; 2], format, state| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(width),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            };
            crate::dlssfg::texture(&desc, state)
        };
        Some(Targets {
            layout,
            ngx: Mutex::new(Latewarp::new()?),
            color: texture(layout.wide(), layout.format, READ)?,
            depth: texture(layout.wide_depth(), DEPTH, READ)?,
            out: texture(layout.wide(), layout.format, WRITE)?,
        })
    }

    /// The middle of our wide output into `output`; both in WRITE before and after.
    fn crop(&self, list: &ID3D12GraphicsCommandList, output: &ID3D12Resource) {
        let (src, dst) = (
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        // SAFETY: same formats, a whole-size destination and a checked box.
        unsafe {
            let at = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(r),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            list.ResourceBarrier(&[
                transition(&self.out, WRITE, src),
                transition(output, WRITE, dst),
            ]);
            list.CopyTextureRegion(
                &at(output),
                0,
                0,
                0,
                &at(&self.out),
                Some(&self.layout.crop()),
            );
            list.ResourceBarrier(&[
                transition(&self.out, src, WRITE),
                transition(output, dst, WRITE),
            ]);
        }
    }
}

/// Kept by the list that recorded a mirrored warp until it has run, the
/// warp failed or not: no range or texture is used again before.
#[must_use]
pub(crate) struct Hold {
    _slot: Arc<()>,
    _pass: Arc<Pass>,
    _targets: Arc<Targets>,
    _resources: [ID3D12Resource; 3],
}

// SAFETY: COM objects and shares, only dropped once the list has run.
unsafe impl Send for Hold {}

#[derive(Default)]
pub(super) struct Margin {
    pass: Option<Arc<Pass>>,
    /// At most two sizes at once, even across resizes.
    targets: [Option<Arc<Targets>>; 2],
    failed: bool,
}

// SAFETY: used under the engine's lock only.
unsafe impl Send for Margin {}

pub(super) fn free_slot<T>(slots: &[Arc<T>]) -> Option<usize> {
    slots.iter().position(|s| Arc::strong_count(s) == 1)
}

pub(super) fn target_slot<T>(slots: &[Option<Arc<T>>], fits: impl Fn(&T) -> bool) -> Option<usize> {
    slots
        .iter()
        .position(|s| s.as_deref().is_some_and(&fits))
        .or_else(|| {
            slots
                .iter()
                .position(|s| s.as_ref().is_none_or(|t| Arc::strong_count(t) == 1))
        })
}

impl Margin {
    /// Not tried again this run; only lists in flight still hold ours.
    fn disable(&mut self) {
        self.failed = true;
        self.targets = [None, None];
        self.pass = None;
    }

    pub(super) fn before_resize(&mut self) {
        // A set a list still holds stays listed, so no third set is made.
        for entry in &mut self.targets {
            if entry.as_ref().is_some_and(|t| Arc::strong_count(t) == 1) {
                *entry = None;
            }
        }
    }

    /// The warp through mirrored margins: inputs in READ before and after,
    /// `output` in WRITE. None: nothing recorded, the caller warps without
    /// margins.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self,
        host: &Host,
        list: &ID3D12GraphicsCommandList,
        color: &ID3D12Resource,
        output: &ID3D12Resource,
        inputs: &WarpFrameInputs,
        target: &View,
        pad: u32,
    ) -> Option<(bool, Hold)> {
        if pad == 0 || self.failed {
            return None;
        }
        // SAFETY: live textures.
        let layout = unsafe {
            Layout::new(
                &color.GetDesc(),
                &inputs.depth.GetDesc(),
                &output.GetDesc(),
                inputs.depth_size,
                pad,
            )?
        };
        if self.pass.is_none() {
            match Pass::new(&host.device) {
                Ok(pass) => self.pass = Some(Arc::new(pass)),
                Err(error) => {
                    tracing::warn!(%error, "frame warp: no mirrored margins (their shader); warping without them");
                    self.disable();
                    return None;
                }
            }
        }
        let pass = self.pass.as_ref()?;
        let slot = free_slot(&pass.slots)?;
        // An NGX feature is never remade at another size while a list may
        // still use it.
        let index = target_slot(&self.targets, |t| t.layout == layout)?;
        if self.targets[index]
            .as_ref()
            .is_none_or(|t| t.layout != layout)
        {
            self.targets[index] = None;
            let Some(made) = Targets::new(&host.device, layout) else {
                tracing::warn!(
                    ?layout,
                    "frame warp: no mirrored margins (their textures); warping without them"
                );
                self.disable();
                return None;
            };
            tracing::info!(?layout, "frame warp: mirrored margins made");
            self.targets[index] = Some(Arc::new(made));
        }
        let targets = self.targets[index].as_ref()?;
        let hold = Hold {
            _slot: pass.slots[slot].clone(),
            _pass: pass.clone(),
            _targets: targets.clone(),
            _resources: [color.clone(), inputs.depth.clone(), output.clone()],
        };
        pass.dispatch(&host.device, list, slot, color, &inputs.depth, targets);
        let ok = targets
            .ngx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .evaluate(
                list,
                &targets.color,
                &targets.depth,
                &targets.out,
                layout.wide(),
                layout.wide_depth(),
                inputs.depth_inverted,
                &layout.camera(target),
                &layout.camera(&inputs.view),
            );
        if ok {
            targets.crop(list, output);
        } else {
            self.disable();
        }
        Some((ok, hold))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(format: DXGI_FORMAT) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 1920,
            Height: 1080,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        }
    }

    fn inputs() -> [D3D12_RESOURCE_DESC; 3] {
        let mut output = desc(DXGI_FORMAT_R8G8B8A8_UNORM);
        output.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        [
            desc(DXGI_FORMAT_R8G8B8A8_TYPELESS),
            desc(DXGI_FORMAT_R32_TYPELESS),
            output,
        ]
    }

    #[test]
    fn the_mirror_shader_compiles() {
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1")).unwrap();
        assert!(code.starts_with(b"DXBC"));
    }

    #[test]
    fn the_crop_keeps_every_pixel_and_both_sides_reflect() {
        let [color, depth, output] = inputs();
        let layout = Layout::new(&color, &depth, &output, [1279, 713], 96).unwrap();
        assert_eq!(layout.constants(), [1920, 1080, 1279, 713, 96, 96, 64, 63]);
        assert_eq!(
            (layout.wide(), layout.wide_depth()),
            ([2112, 1272], [1407, 839])
        );
        let crop = layout.crop();
        assert_eq!(
            (crop.left, crop.top, crop.right, crop.bottom),
            (96, 96, 2016, 1176)
        );
        // The shader's one reflection against a periodic mirror, a margin
        // as wide as the picture included.
        for (n, pad) in [(1920i32, 96), (713, 63), (1, 1), (8, 8)] {
            for p in -pad..n + pad {
                let wrapped = p.rem_euclid(2 * n);
                let expected = if wrapped < n {
                    wrapped
                } else {
                    2 * n - 1 - wrapped
                };
                assert_eq!(p.max(-1 - p).min(2 * n - 1 - p), expected);
            }
        }
    }

    #[test]
    fn the_wide_camera_sees_the_picture_where_the_crop_puts_it() {
        let [color, depth, output] = inputs();
        let layout = Layout::new(&color, &depth, &output, [1280, 720], 96).unwrap();
        let view = crate::framewarp::predict::tests::test_view([1.0, 2.0, 3.0], 0.03, -0.01);
        let wide = layout.camera(&view);
        assert_eq!(
            (wide.to_world, wide.from_world),
            (view.to_world, view.from_world)
        );
        for i in 0..2 {
            for x in [-1.0, -0.25, 0.0, 0.5, 1.0] {
                let projected = x * wide.to_clip[i][i] / view.to_clip[i][i];
                let cropped = (projected + 1.0) * 0.5 * f64::from(layout.wide()[i]) - 96.0;
                assert!((cropped - (x + 1.0) * 0.5 * f64::from(layout.size[i])).abs() < 1e-9);
            }
            assert!((wide.from_clip[i][i] * wide.to_clip[i][i] - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn views_fit_the_textures_and_the_output() {
        let [mut color, mut depth, mut output] = inputs();
        let plan = |c: &_, d: &_, o: &_| Layout::new(c, d, o, [1280, 720], 96);
        for (from, srv) in [
            (DXGI_FORMAT_R32_TYPELESS, DEPTH),
            (DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_R16_UNORM),
            (
                DXGI_FORMAT_R24G8_TYPELESS,
                DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            ),
            (
                DXGI_FORMAT_R32G8X24_TYPELESS,
                DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
            ),
        ] {
            depth.Format = from;
            let layout = plan(&color, &depth, &output).unwrap();
            assert_eq!(
                (layout.depth_srv, layout.format),
                (srv, DXGI_FORMAT_R8G8B8A8_UNORM)
            );
        }
        depth.Format = DXGI_FORMAT_D32_FLOAT;
        assert!(plan(&color, &depth, &output).is_none());
        depth.Format = DEPTH;
        color.Format = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
        assert!(plan(&color, &depth, &output).is_none());
        color.Format = DXGI_FORMAT_R16G16B16A16_TYPELESS;
        assert!(plan(&color, &depth, &output).is_none());
        output.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
        assert!(plan(&color, &depth, &output).is_some());
        depth.Flags = D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
        assert!(plan(&color, &depth, &output).is_none());
    }

    #[test]
    fn no_margin_odd_sizes_and_huge_textures_fall_back() {
        let [mut color, depth, mut output] = inputs();
        for (size, pad) in [
            ([1280, 720], 0),
            ([1280, 720], 257),
            ([0, 720], 96),
            ([1921, 1080], 96),
            ([1, 1], 8),
            ([u32::MAX, 1], u32::MAX),
        ] {
            assert!(Layout::new(&color, &depth, &output, size, pad).is_none());
        }
        color.SampleDesc.Count = 4;
        assert!(Layout::new(&color, &depth, &output, [1280, 720], 96).is_none());
        color.SampleDesc.Count = 1;
        for width in [95, 16384, u64::MAX] {
            (color.Width, output.Width) = (width, width);
            assert!(Layout::new(&color, &depth, &output, [1280, 720], 96).is_none());
        }
        (color.Width, output.Width, color.Height, output.Height) = (8192, 8192, 8192, 8192);
        assert!(Layout::new(&color, &depth, &output, [1280, 720], 96).is_none());
    }

    #[test]
    fn ranges_and_textures_a_list_holds_are_not_taken() {
        let slots: [_; SLOTS] = std::array::from_fn(|_| Arc::new(()));
        let mut held = slots.to_vec();
        assert_eq!(free_slot(&slots), None);
        held.remove(3);
        assert_eq!(free_slot(&slots), Some(3));
        let sets = [Some(Arc::new(1)), Some(Arc::new(2))];
        let mut guards = sets.clone();
        assert_eq!(target_slot(&sets, |n| *n == 2), Some(1));
        assert_eq!(target_slot(&sets, |n| *n == 3), None);
        drop(guards[0].take());
        assert_eq!(target_slot(&sets, |n| *n == 3), Some(0));
        assert_eq!(target_slot(&sets, |n| *n == 2), Some(1));
    }
}
