//! The guides' decode pass: ray reconstruction reads linear diffuse albedo,
//! world normals in `[-1, 1]` with linear roughness in alpha, and the
//! specular albedo integrated over the view (no sRGB formats, no packing).
//! The title's G-buffer ([`super::gbuffer`]) holds them encoded, so a compute
//! shader of ours, recorded on the host list right before the evaluation,
//! writes them into three RGBA16F textures of ours at the scene's size. Our
//! own pass, compiled with the system's compiler: no title shader or
//! pipeline is touched, and nothing of ours enters the pipeline cache.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

/// A side of the square of pixels a thread group decodes.
const GROUP: u32 = 8;
/// Descriptor heaps taken in turn, one per evaluation: none is rewritten
/// while a frame in flight may still read it.
const HEAPS: usize = 16;
/// Views in a heap: the three G-buffer targets, then our three outputs.
const VIEWS: u32 = 6;
/// Root constants: size, then the camera (right + x scale, up + y scale, back).
const CONSTANTS: usize = 16;

/// The outputs' state between passes and when handed to NGX.
const READ: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);

const SOURCE: &str = r#"
#define ROOT "RootConstants(num32BitConstants=16, b0), DescriptorTable(SRV(t0, numDescriptors=3), UAV(u0, numDescriptors=3))"

cbuffer Frame : register(b0)
{
    uint2 size;
    uint2 unused;
    float4 right_sx;   // camera right in the world, clip x scale
    float4 up_sy;      // camera up in the world, clip y scale
    float4 back;       // camera back in the world (it looks down -back)
};

Texture2D<float4> g_albedo : register(t0);
Texture2D<float4> g_normal : register(t1);
Texture2D<float4> g_specular : register(t2);
RWTexture2D<float4> o_albedo : register(u0);
RWTexture2D<float4> o_normal_roughness : register(u1);
RWTexture2D<float4> o_specular : register(u2);

float finite_or(float v, float fallback)
{
    return isfinite(v) ? v : fallback;
}

// 24-bit octahedral normal in green, blue and alpha: 12 bits of x then 12
// of y, low byte first.
float3 unpack_normal(float3 gba)
{
    uint3 b = (uint3)round(saturate(gba) * 255.0);
    float2 e = float2(b.x | ((b.y & 0xFu) << 8), (b.y >> 4) | (b.z << 4)) / 4095.0 * 2.0 - 1.0;
    float3 n = float3(e.x, e.y, 1.0 - abs(e.x) - abs(e.y));
    float t = saturate(-n.z);
    n.xy += float2(n.x >= 0.0 ? -t : t, n.y >= 0.0 ? -t : t);
    return normalize(n);
}

// Split-sum environment BRDF, analytic fit for real-time use.
float3 environment_brdf(float3 f0, float roughness, float n_dot_v)
{
    const float4 c0 = float4(-1.0, -0.0275, -0.572, 0.022);
    const float4 c1 = float4(1.0, 0.0425, 1.04, -0.04);
    float4 r = roughness * c0 + c1;
    float a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
    float2 ab = float2(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void decode_guides(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size))
        return;
    float4 a = g_albedo[id.xy];
    float4 n = g_normal[id.xy];
    float4 s = g_specular[id.xy];
    if (!any(a.rgb) && !any(n) && !any(s.rgb))
    {
        // Nothing drawn here (the sky): a neutral surface, no specular.
        o_albedo[id.xy] = float4(0.5, 0.5, 0.5, 1.0);
        o_normal_roughness[id.xy] = float4(0.0, 0.0, 1.0, 1.0);
        o_specular[id.xy] = float4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    o_albedo[id.xy] = float4(saturate(float3(finite_or(a.r, 0.0), finite_or(a.g, 0.0), finite_or(a.b, 0.0))), 1.0);

    float smooth = saturate(finite_or(n.r, 0.0));
    float roughness = 1.0 - smooth;
    float3 normal = all(isfinite(n.gba)) ? unpack_normal(n.gba) : float3(0.0, 0.0, 1.0);
    o_normal_roughness[id.xy] = float4(normal, roughness);

    // Stored sqrt(1 - sqrt(1 - F0)): F0 = e^2 (2 - e^2).
    float3 e = saturate(float3(finite_or(s.r, 0.0), finite_or(s.g, 0.0), finite_or(s.b, 0.0)));
    float3 e2 = e * e;
    float3 f0 = e2 * (2.0 - e2);
    float2 ndc = ((float2(id.xy) + 0.5) / float2(size) * 2.0 - 1.0) * float2(1.0, -1.0);
    float3 to_eye = normalize(back.xyz - ndc.x / right_sx.w * right_sx.xyz - ndc.y / up_sy.w * up_sy.xyz);
    float n_dot_v = saturate(abs(dot(normal, to_eye)));
    o_specular[id.xy] = float4(saturate(environment_brdf(f0, roughness, n_dot_v)), 1.0);
}
"#;

struct Pass {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// The pass once made: made on a thread of its own at the first ask (until
/// then the frames go to Super Resolution); `None` if it could not be made.
static MADE: OnceLock<Option<Pass>> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

fn pass() -> Option<&'static Pass> {
    if let Some(made) = MADE.get() {
        return made.as_ref();
    }
    if !STARTED.swap(true, Ordering::AcqRel)
        && std::thread::Builder::new().name("leonida-rr-decode".into()).spawn(|| drop(MADE.set(make()))).is_err()
    {
        let _ = MADE.set(None);
    }
    None
}

/// Starts making the pass (ray reconstruction was asked for).
pub(super) fn prepare() {
    let _ = pass();
}

pub(super) fn ready() -> bool {
    pass().is_some()
}

/// The pass was tried and could not be made.
pub(super) fn failed() -> bool {
    MADE.get().is_some_and(Option::is_none)
}

fn make() -> Option<Pass> {
    let host = crate::host::host()?;
    let code = match crate::host::compile(SOURCE, s!("decode_guides"), s!("cs_5_1")) {
        Ok(code) => code,
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the guide decode shader did not compile");
            return None;
        }
    };
    // SAFETY: the compiled code's own bytes and the root signature in them.
    let made = unsafe {
        host.device.CreateRootSignature::<ID3D12RootSignature>(0, &code).and_then(|root| {
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let pso = host.device.CreateComputePipelineState::<ID3D12PipelineState>(&desc)?;
            Ok(Pass { root, pso })
        })
    };
    match made {
        Ok(pass) => {
            tracing::info!("DLSS Ray Reconstruction: the guide decode pass is made");
            Some(pass)
        }
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the guide decode pass was not made");
            None
        }
    }
}

/// Our decoded guides at a size. Every list that names them holds a share
/// until it has run.
pub(crate) struct Outputs {
    size: [u32; 2],
    pub(crate) albedo: ID3D12Resource,
    pub(crate) normal_roughness: ID3D12Resource,
    pub(crate) specular: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Outputs {}
// SAFETY: as above.
unsafe impl Sync for Outputs {}

static OUTPUTS: Mutex<Option<Arc<Outputs>>> = Mutex::new(None);
struct Heaps(Vec<ID3D12DescriptorHeap>);
// SAFETY: as above.
unsafe impl Send for Heaps {}
static HEAP_RING: Mutex<Heaps> = Mutex::new(Heaps(Vec::new()));
static NEXT_HEAP: AtomicUsize = AtomicUsize::new(0);

fn output(device: &ID3D12Device, size: [u32; 2]) -> Result<ID3D12Resource, &'static str> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, READ, None, &mut made) }
        .map_err(|_| "no texture for the decoded guides")?;
    let made = made.ok_or("no texture for the decoded guides")?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
    Ok(made)
}

/// A G-buffer target's format as the pass reads it: decoded from sRGB for
/// the albedo bound sRGB, else its bytes as they are.
fn view_format(format: DXGI_FORMAT, srgb: bool) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB if srgb => DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
        DXGI_FORMAT_R8G8B8A8_TYPELESS | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => DXGI_FORMAT_R8G8B8A8_UNORM,
        other => other,
    }
}

/// The root constants: the size, then the camera's axes in the world (the
/// columns of the row-vector world-to-view matrix) with the clip scales.
fn constants(size: [u32; 2], [to_view, to_clip]: &[[[f32; 4]; 4]; 2]) -> [u32; CONSTANTS] {
    let column = |j: usize| [to_view[0][j], to_view[1][j], to_view[2][j]];
    let [r, u, b] = [column(0), column(1), column(2)];
    let f = [r[0], r[1], r[2], to_clip[0][0], u[0], u[1], u[2], to_clip[1][1], b[0], b[1], b[2], 0.0].map(f32::to_bits);
    let mut words = [0; CONSTANTS];
    words[0] = size[0];
    words[1] = size[1];
    words[4..].copy_from_slice(&f);
    words
}

/// Records the decode of `inputs` (host textures of the albedo, normals and
/// specular targets, readable by a compute shader) into `list` for a `size`
/// scene. Leaves the list's heaps, root signature and pipeline changed: the
/// caller restores the title's. The outputs are in [`READ`] and held by
/// `list`.
pub(crate) fn record(
    list: &crate::host::HostList,
    inputs: [&ID3D12Resource; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    camera: &[[[f32; 4]; 4]; 2],
) -> Result<Arc<Outputs>, &'static str> {
    let pass = pass().ok_or("the guide decode pass is not made yet")?;
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let outputs = {
        let mut slot = OUTPUTS.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref().filter(|o| o.size == size) {
            Some(o) => o.clone(),
            None => {
                let made = Arc::new(Outputs {
                    size,
                    albedo: output(device, size)?,
                    normal_roughness: output(device, size)?,
                    specular: output(device, size)?,
                });
                // The old ones go once the lists that named them have run.
                *slot = Some(made.clone());
                made
            }
        }
    };
    let heap = {
        let mut ring = HEAP_RING.lock().unwrap_or_else(|e| e.into_inner());
        while ring.0.len() < HEAPS {
            // SAFETY: a plain creation.
            let made = unsafe {
                device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
            };
            ring.0.push(made.map_err(|_| "no descriptor heap for the guide decode")?);
        }
        ring.0[NEXT_HEAP.fetch_add(1, Ordering::Relaxed) % HEAPS].clone()
    };
    let words = constants(size, camera);
    let outs = [&outputs.albedo, &outputs.normal_roughness, &outputs.specular];
    let l = &list.list;
    // SAFETY: an open list; views of live textures in a heap no frame in
    // flight reads (taken in turn); the outputs go from READ to unordered
    // access and back around the dispatch.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
        for (i, input) in inputs.iter().enumerate() {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: view_format(input.GetDesc().Format, i == 0 && albedo_srgb),
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() },
                },
            };
            device.CreateShaderResourceView(Some(*input), Some(&desc), at(i));
        }
        for (i, out) in outs.iter().enumerate() {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
            };
            device.CreateUnorderedAccessView(Some(*out), None::<&ID3D12Resource>, Some(&desc), at(3 + i));
        }
        let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, READ, uav)));
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, CONSTANTS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, uav, READ)));
    }
    list.keep(&heap);
    list.hold(Box::new(outputs.clone()));
    Ok(outputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_decode_shader_compiles() {
        if let Err(e) = crate::host::compile(SOURCE, s!("decode_guides"), s!("cs_5_1")) {
            panic!("{e}");
        }
    }

    #[test]
    fn the_constants_carry_the_camera_axes_and_clip_scales() {
        let to_view = [[0.0, 0.0, 1.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [12.0, 34.0, 56.0, 1.0]];
        let mut to_clip = [[0.0; 4]; 4];
        to_clip[0][0] = 1.25;
        to_clip[1][1] = 2.5;
        let w = constants([1920, 1080], &[to_view, to_clip]);
        assert_eq!(&w[..2], &[1920, 1080]);
        assert_eq!(
            w[4..].iter().map(|&b| f32::from_bits(b)).collect::<Vec<_>>(),
            [0.0, -1.0, 0.0, 1.25, 0.0, 0.0, 1.0, 2.5, 1.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn only_rgba8_targets_change_view_format() {
        assert_eq!(view_format(DXGI_FORMAT_R8G8B8A8_TYPELESS, true), DXGI_FORMAT_R8G8B8A8_UNORM_SRGB);
        assert_eq!(view_format(DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, false), DXGI_FORMAT_R8G8B8A8_UNORM);
        assert_eq!(view_format(DXGI_FORMAT_R8G8B8A8_UNORM, false), DXGI_FORMAT_R8G8B8A8_UNORM);
    }
}
