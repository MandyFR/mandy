//! Leonida: the game's picture behind the open F1 settings menu (`super::menu`), blurred and darkened so that the
//! menu's window reads over it while the game stays visible around it.
//!
//! Recorded on the present's own list, on the swap chain's buffer itself and before our overlays: with frame
//! generation (DLSS-G, FSR 3/4) this is the real frame, and the menu goes on the overlays' layer after it
//! (`super::ui_layer`), so it is laid over every frame shown, sharp. The buffer is copied once, brought down to a
//! quarter of its size (four bilinear taps, a 4x4 box), blurred there twice by a separable nine-tap Gaussian (five
//! bilinear taps a pass) and drawn back over the whole buffer, darkened. It costs only while the menu is open (a
//! full-size copy and draws at a sixteenth of the pixels). `LEONIDA_MENU_BLUR=0`: no blur, the picture only
//! darkened. On an HDR10 buffer the code values are blurred and scaled as they are (the menu is drawn over at paper
//! white anyway).

use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Host, HostList, transition};

/// `LEONIDA_MENU_BLUR` (on; `0`: the picture behind the menu only darkened), read once.
pub(super) fn blur_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switch_on(std::env::var("LEONIDA_MENU_BLUR").ok().as_deref()))
}

/// The switch from its value: on unless it says `0`.
fn switch_on(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.trim() != "0")
}

/// How much of the picture's light is left behind the menu.
const DIM: f32 = 0.55;
/// The blurred picture is this many times smaller each way.
const DOWN: u32 = 4;
/// Blur passes (each horizontal then vertical) at that size.
const PASSES: usize = 2;
/// The intermediate pictures' format: enough for HDR's code values and scRGB.
const SMALL: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

const SOURCE: &str = r#"
#define RS "RootConstants(num32BitConstants=4, b0), DescriptorTable(SRV(t0)), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP, addressW=TEXTURE_ADDRESS_CLAMP)"
cbuffer C : register(b0) { float2 texel; float2 extra; };
Texture2D<float4> src : register(t0);
SamplerState lin : register(s0);
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
[RootSignature(RS)]
V vs(uint id : SV_VertexID) {
    float2 uv = float2((id << 1) & 2, id & 2);
    V v;
    v.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    v.uv = uv;
    return v;
}
// A quarter of the size: four bilinear taps one source texel off the centre, a 4x4 box.
[RootSignature(RS)]
float4 down(V v) : SV_Target {
    float2 t = texel;
    return 0.25 * (src.Sample(lin, v.uv + t * float2(-1, -1)) + src.Sample(lin, v.uv + t * float2(1, -1))
                 + src.Sample(lin, v.uv + t * float2(-1, 1)) + src.Sample(lin, v.uv + t * float2(1, 1)));
}
// Nine Gaussian taps in five bilinear ones along `extra` (a texel's step).
[RootSignature(RS)]
float4 blur(V v) : SV_Target {
    float2 d = texel * extra;
    float4 c = src.Sample(lin, v.uv) * 0.2270270270;
    c += (src.Sample(lin, v.uv + d * 1.3846153846) + src.Sample(lin, v.uv - d * 1.3846153846)) * 0.3162162162;
    c += (src.Sample(lin, v.uv + d * 3.2307692308) + src.Sample(lin, v.uv - d * 3.2307692308)) * 0.0702702703;
    return c;
}
// Back over the whole buffer, darkened by `extra.x`.
[RootSignature(RS)]
float4 back(V v) : SV_Target {
    float4 c = src.Sample(lin, v.uv);
    return float4(c.rgb * extra.x, 1.0);
}
"#;

fn compile(entry: windows::core::PCSTR, target: windows::core::PCSTR) -> windows::core::Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; the out pointers are ours.
    let made = unsafe {
        D3DCompile(SOURCE.as_ptr().cast(), SOURCE.len(), windows::core::s!("leonida menu blur"), None, None, entry, target, 0, 0, &mut code, Some(&mut errors))
    };
    if let Err(e) = made {
        if let Some(errors) = errors {
            // SAFETY: the blob's own bytes.
            let text = unsafe { std::slice::from_raw_parts(errors.GetBufferPointer().cast::<u8>(), errors.GetBufferSize()) };
            tracing::warn!(errors = %String::from_utf8_lossy(text), "the menu's blur was not compiled");
        }
        return Err(e);
    }
    code.ok_or_else(windows::core::Error::empty)
}

fn bytecode(blob: &ID3DBlob) -> D3D12_SHADER_BYTECODE {
    // SAFETY: the blob's own bytes, alive as long as it is (kept beside the pipelines made from it).
    unsafe { D3D12_SHADER_BYTECODE { pShaderBytecode: blob.GetBufferPointer(), BytecodeLength: blob.GetBufferSize() } }
}

/// The three pipelines: down and blur into [`SMALL`], back into the buffer's format.
struct Pipes {
    root: ID3D12RootSignature,
    down: ID3D12PipelineState,
    blur: ID3D12PipelineState,
    back: ID3D12PipelineState,
    format: DXGI_FORMAT,
}

fn pipes(device: &ID3D12Device, format: DXGI_FORMAT) -> windows::core::Result<Pipes> {
    let vs = compile(windows::core::s!("vs"), windows::core::s!("vs_5_1"))?;
    let down = compile(windows::core::s!("down"), windows::core::s!("ps_5_1"))?;
    let blur = compile(windows::core::s!("blur"), windows::core::s!("ps_5_1"))?;
    let back = compile(windows::core::s!("back"), windows::core::s!("ps_5_1"))?;
    // SAFETY: the blobs' own bytes (the root signature is inside them); plain object creation.
    unsafe {
        let vs_bytes = std::slice::from_raw_parts(vs.GetBufferPointer().cast::<u8>(), vs.GetBufferSize());
        let root: ID3D12RootSignature = device.CreateRootSignature(0, vs_bytes)?;
        let make = |ps: &ID3DBlob, target: DXGI_FORMAT| -> windows::core::Result<ID3D12PipelineState> {
            let mut blend = D3D12_BLEND_DESC::default();
            blend.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
            let mut formats = [DXGI_FORMAT_UNKNOWN; 8];
            formats[0] = target;
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                VS: bytecode(&vs),
                PS: bytecode(ps),
                BlendState: blend,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: formats,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState(&desc)
        };
        Ok(Pipes { down: make(&down, SMALL)?, blur: make(&blur, SMALL)?, back: make(&back, format)?, root, format })
    }
}

/// The pictures of one buffer size and format: the buffer's copy, the two small ones, and their views.
struct Chain {
    copy: ID3D12Resource,
    small: [ID3D12Resource; 2],
    /// Views of `copy`, `small[0]`, `small[1]`, in this order.
    views: ID3D12DescriptorHeap,
    step: u32,
    size: (u32, u32),
    small_size: (u32, u32),
    format: DXGI_FORMAT,
}

fn texture(device: &ID3D12Device, (width, height): (u32, u32), format: DXGI_FORMAT, target: bool, state: D3D12_RESOURCE_STATES) -> Option<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(width.max(1)),
        Height: height.max(1),
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: if target { D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET } else { D3D12_RESOURCE_FLAG_NONE },
        ..Default::default()
    };
    let clear = D3D12_CLEAR_VALUE { Format: format, Anonymous: D3D12_CLEAR_VALUE_0 { Color: [0.0; 4] } };
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    unsafe {
        device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, target.then_some(&clear as *const _), &mut texture)
            .ok()?;
    }
    texture
}

/// The small pictures' size for a buffer of `size`: a [`DOWN`]th each way, one pixel at least.
fn small_size((width, height): (u32, u32)) -> (u32, u32) {
    (width.div_ceil(DOWN).max(1), height.div_ceil(DOWN).max(1))
}

fn chain(device: &ID3D12Device, size: (u32, u32), format: DXGI_FORMAT) -> Option<Chain> {
    let copy = texture(device, size, format, false, D3D12_RESOURCE_STATE_COPY_DEST)?;
    let small_size = small_size(size);
    let small = [
        texture(device, small_size, SMALL, true, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)?,
        texture(device, small_size, SMALL, true, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)?,
    ];
    // SAFETY: plain creation of a heap of three views and the views.
    unsafe {
        let views: ID3D12DescriptorHeap = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: 3,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .ok()?;
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        let mut at = views.GetCPUDescriptorHandleForHeapStart();
        for resource in [&copy, &small[0], &small[1]] {
            device.CreateShaderResourceView(resource, None, at);
            at.ptr += step as usize;
        }
        Some(Chain { copy, small, views, step, size, small_size, format })
    }
}

/// The blur of a presenter.
#[derive(Default)]
pub(super) struct Backdrop {
    pipes: Option<Pipes>,
    chain: Option<Chain>,
    /// It could not be made or drawn: the menu is drawn over the sharp picture for the rest of the run.
    failed: bool,
}

// SAFETY: free-threaded D3D12 objects, used under the presenter's lock.
unsafe impl Send for Backdrop {}

impl Backdrop {
    /// Blurs and darkens `back` (a swap chain buffer in the copy-destination state, left in it).
    pub(super) fn draw(&mut self, host: &Host, list: &HostList, back: &ID3D12Resource, _shown: (u32, u32), _format: DXGI_FORMAT) {
        if self.failed {
            return;
        }
        if let Err(e) = self.record(host, list, back) {
            tracing::warn!(error = %e, "the picture behind the menu could not be blurred; the menu is drawn over it as it is");
            self.failed = true;
        }
    }

    fn record(&mut self, host: &Host, list: &HostList, back: &ID3D12Resource) -> windows::core::Result<()> {
        // SAFETY: a live resource.
        let desc = unsafe { back.GetDesc() };
        let (size, format) = ((desc.Width as u32, desc.Height), desc.Format);
        if self.pipes.as_ref().is_none_or(|p| p.format != format) {
            self.pipes = Some(pipes(&host.device, format)?);
        }
        if self.chain.as_ref().is_none_or(|c| c.size != size || c.format != format) {
            // (Lists that used the old ones keep them until they have run.)
            self.chain = Some(chain(&host.device, size, format).ok_or_else(windows::core::Error::empty)?);
        }
        let (Some(pipes), Some(chain)) = (self.pipes.as_ref(), self.chain.as_ref()) else {
            return Err(windows::core::Error::empty());
        };
        for object in [&chain.copy, &chain.small[0], &chain.small[1]] {
            list.keep(object);
        }
        list.keep(&chain.views);
        list.keep(&pipes.root);
        for pso in [&pipes.down, &pipes.blur, &pipes.back] {
            list.keep(pso);
        }
        let l = &list.list;
        // SAFETY: an open list; live resources in the states each barrier says.
        unsafe {
            // The buffer's copy.
            l.ResourceBarrier(&[transition(back, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            l.CopyResource(&chain.copy, back);
            l.ResourceBarrier(&[
                transition(back, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET),
                transition(&chain.copy, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE),
            ]);
            l.SetGraphicsRootSignature(&pipes.root);
            l.SetDescriptorHeaps(&[Some(chain.views.clone())]);
            l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let view = |i: u32| {
                let mut at = chain.views.GetGPUDescriptorHandleForHeapStart();
                at.ptr += u64::from(i * chain.step);
                at
            };
            let full = (chain.size.0 as f32, chain.size.1 as f32);
            let small = (chain.small_size.0 as f32, chain.small_size.1 as f32);
            // A pass: `from` (a view) into `to` of `to_size`, with `pso` and constants.
            let pass = |pso: &ID3D12PipelineState, from: u32, to: &ID3D12Resource, to_size: (u32, u32), constants: [f32; 4]| {
                l.SetPipelineState(pso);
                l.SetGraphicsRootDescriptorTable(1, view(from));
                l.SetGraphicsRoot32BitConstants(0, 4, constants.as_ptr().cast(), 0);
                l.RSSetViewports(&[D3D12_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: to_size.0 as f32,
                    Height: to_size.1 as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]);
                l.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: to_size.0 as i32, bottom: to_size.1 as i32 }]);
                let target = host.rtv(Some(to), None);
                l.OMSetRenderTargets(1, Some(&target), false, None);
                l.DrawInstanced(3, 1, 0, 0);
            };
            // Into a small picture (in the pixel-shader-resource state between passes).
            let into_small = |pso: &ID3D12PipelineState, from: u32, to: usize, constants: [f32; 4]| {
                l.ResourceBarrier(&[transition(&chain.small[to], D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET)]);
                pass(pso, from, &chain.small[to], chain.small_size, constants);
                l.ResourceBarrier(&[transition(&chain.small[to], D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE)]);
            };
            let last = if blur_on() {
                into_small(&pipes.down, 0, 0, [1.0 / full.0, 1.0 / full.1, 0.0, 0.0]);
                for _ in 0..PASSES {
                    into_small(&pipes.blur, 1, 1, [1.0 / small.0, 1.0 / small.1, 1.0, 0.0]);
                    into_small(&pipes.blur, 2, 0, [1.0 / small.0, 1.0 / small.1, 0.0, 1.0]);
                }
                1
            } else {
                0
            };
            // Back over the whole buffer, darkened.
            pass(&pipes.back, last, back, chain.size, [0.0, 0.0, DIM, 0.0]);
            l.ResourceBarrier(&[
                transition(back, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST),
                transition(&chain.copy, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_DEST),
            ]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_on_unless_zero() {
        for on in [None, Some(""), Some("1"), Some("yes")] {
            assert!(switch_on(on), "{on:?}");
        }
        assert!(!switch_on(Some("0")));
        assert!(!switch_on(Some(" 0 ")));
    }

    #[test]
    fn the_small_pictures_are_a_quarter_each_way_and_never_empty() {
        assert_eq!(small_size((1920, 1080)), (480, 270));
        assert_eq!(small_size((2561, 1441)), (641, 361));
        assert_eq!(small_size((1, 1)), (1, 1));
    }
}
