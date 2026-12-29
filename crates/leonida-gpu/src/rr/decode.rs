//! The guides' decode pass: ray reconstruction reads linear diffuse albedo,
//! world normals in `[-1, 1]` with linear roughness in alpha, and the
//! specular albedo integrated over the view (no sRGB formats, no packing).
//! The title's G-buffer ([`super::gbuffer`]) holds them encoded, so a compute
//! shader of ours, recorded on the host list right before the evaluation,
//! writes them into three RGBA16F textures of ours at the scene's size. Our
//! own pass, compiled with the system's compiler: no title shader or
//! pipeline is touched, and nothing of ours enters the pipeline cache.
//!
//! With `LEONIDA_RR_HIT_DISTANCE` ([`super::hit`]) a second variant of the same shader is made
//! ([`variant`]) and used for the frames that have a copy of how far the reflections' rays went: it
//! writes a fourth output, `DLSSD.SpecularHitDistance`, in metres. The pass above is the same text
//! and the same objects whether that is on or not.
//!
//! Adapted from GPL-3.0 ports (see docs/credits.md).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::pool::Slot;
use super::{hit, motion, water};

/// A side of the square of pixels a thread group decodes.
pub(super) const GROUP: u32 = 8;
/// Descriptor heaps taken in turn, one per evaluation: none is rewritten
/// while a frame in flight may still read it.
const HEAPS: usize = 16;
/// Views in a heap: the three G-buffer targets, then our three outputs.
const VIEWS: u32 = 6;
/// Root constants: size, then the camera (right + x scale, up + y scale, back).
const CONSTANTS: usize = 16;

/// The outputs' state between passes and when handed to NGX.
pub(crate) const READ: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);

pub(super) const SOURCE: &str = r#"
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

/// The constants and the functions of [`SOURCE`], for a pass over the guides; none if it has no such
/// parts any more.
pub(super) fn shared() -> Option<String> {
    let part = |from: &str, to: &str| {
        let start = SOURCE.find(from)?;
        Some(&SOURCE[start..start + SOURCE[start..].find(to)?])
    };
    let constants = part("cbuffer Frame", "Texture2D<float4> g_albedo")?;
    let functions = part("// 24-bit octahedral normal", "[RootSignature(ROOT)]")?;
    Some(format!("{constants}{functions}"))
}

/// Views in a heap of the variant: four inputs, then four outputs.
const HIT_VIEWS: u32 = 8;

/// What the variant changes in [`SOURCE`], each once: the text before, and after.
const VARIANT: [(&str, &str); 4] = [
    (
        "DescriptorTable(SRV(t0, numDescriptors=3), UAV(u0, numDescriptors=3))",
        "DescriptorTable(SRV(t0, numDescriptors=4), UAV(u0, numDescriptors=4))",
    ),
    (
        "RWTexture2D<float4> o_specular : register(u2);\n",
        concat!(
            "RWTexture2D<float4> o_specular : register(u2);\n",
            "// The copy of the distances of the scene's rays, and the distance for NGX.\n",
            "Texture2D<float4> g_rays : register(t3);\n",
            "RWTexture2D<float> o_hit : register(u3);\n"
        ),
    ),
    (
        "        o_specular[id.xy] = float4(0.0, 0.0, 0.0, 1.0);\n        return;\n",
        "        o_specular[id.xy] = float4(0.0, 0.0, 0.0, 1.0);\n        o_hit[id.xy] = FAR;\n        return;\n",
    ),
    (
        "    o_specular[id.xy] = float4(saturate(environment_brdf(f0, roughness, n_dot_v)), 1.0);\n}",
        concat!(
            "    o_specular[id.xy] = float4(saturate(environment_brdf(f0, roughness, n_dot_v)), 1.0);\n",
            "    // (The title sends no ray for a rough surface: what its texture holds there is another's.)\n",
            "    float went = 0.0;\n",
            "    if (roughness < 0.85)\n",
            "        went = ray_distance(g_rays, id.xy, false);\n",
            "    o_hit[id.xy] = went;\n}"
        ),
    ),
];

/// Where the function below goes in the variant: in front of the entry point.
const ENTRY: &str = "[RootSignature(ROOT)]\n";

/// How far the ray of a pixel went, by a copy of the title's distances ([`hit`]): for the variant,
/// and for the water's overlay ([`water::source`]).
pub(super) const DISTANCE_HLSL: &str = r#"// What is given for a ray that found nothing (the title has 10000 for it): the largest half.
static const float FAR = 65504.0;

// How far the ray of pixel `id` went, by the copy `rays`, which covers the picture at a size of its
// own: the pixel's texel, else the nearest of the eight around it that has a ray. 0: none.
// Below zero the water's rays found nothing; of the scene's the sign says nothing.
float ray_distance(Texture2D<float4> rays, uint2 id, bool below_zero_is_far)
{
    static const int2 NEAREST[9] = {
        int2(0, 0), int2(-1, 0), int2(1, 0), int2(0, -1), int2(0, 1),
        int2(-1, -1), int2(1, -1), int2(-1, 1), int2(1, 1)
    };
    uint2 extent;
    rays.GetDimensions(extent.x, extent.y);
    if (any(extent == 0u))
        return 0.0;
    int2 at = int2(id * extent / size);
    [loop] for (int i = 0; i < 9; ++i)
    {
        // (A load outside the copy gives 0.)
        float d = rays.Load(int3(at + NEAREST[i], 0)).x;
        if (!isfinite(d) || d == 0.0)
            continue;
        if (below_zero_is_far && d < 0.0)
            return FAR;
        return abs(d) >= 9999.0 ? FAR : abs(d);
    }
    return 0.0;
}

"#;

/// [`SOURCE`] with the hit distance written as a fourth output, or the change that does not apply
/// (the source was edited without the variant).
fn variant(source: &str) -> Result<String, &'static str> {
    let mut text = source.to_owned();
    for (before, after) in VARIANT {
        if text.matches(before).count() != 1 {
            return Err(before);
        }
        text = text.replacen(before, after, 1);
    }
    if text.matches(ENTRY).count() != 1 {
        return Err(ENTRY);
    }
    Ok(text.replacen(ENTRY, &format!("{DISTANCE_HLSL}{ENTRY}"), 1))
}

pub(crate) struct Pass {
    pub(crate) root: ID3D12RootSignature,
    pub(crate) pso: ID3D12PipelineState,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// The pass once made: made on a thread of its own at the first ask (until
/// then the frames go to Super Resolution); `None` if it could not be made.
static MADE: OnceLock<Option<Pass>> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);
/// The variant that writes the hit distance, made after the pass and only with
/// `LEONIDA_RR_HIT_DISTANCE` on (`None` once tried and not made).
static HIT_MADE: OnceLock<Option<Pass>> = OnceLock::new();

fn pass() -> Option<&'static Pass> {
    if let Some(made) = MADE.get() {
        return made.as_ref();
    }
    if !STARTED.swap(true, Ordering::AcqRel)
        && std::thread::Builder::new()
            .name("leonida-rr-decode".into())
            .spawn(|| {
                drop(MADE.set(make()));
                if hit::switch_on() {
                    drop(HIT_MADE.set(make_variant()));
                }
                if water::switch_on() {
                    water::make();
                }
                if motion::switch_on() {
                    motion::make();
                }
            })
            .is_err()
    {
        let _ = MADE.set(None);
    }
    None
}

/// Starts making the pass (ray reconstruction was asked for).
pub(crate) fn prepare() {
    let _ = pass();
}

pub(super) fn ready() -> bool {
    pass().is_some()
}

/// The variant, if it is made.
fn variant_pass() -> Option<&'static Pass> {
    HIT_MADE.get().and_then(Option::as_ref)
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
    match build(&host.device, &code) {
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

/// The root signature and pipeline of compiled `code`, which carries its own root signature.
pub(crate) fn build(device: &ID3D12Device, code: &[u8]) -> windows::core::Result<Pass> {
    // SAFETY: the compiled code's own bytes and the root signature in them.
    unsafe {
        device.CreateRootSignature::<ID3D12RootSignature>(0, code).and_then(|root| {
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let pso = device.CreateComputePipelineState::<ID3D12PipelineState>(&desc)?;
            Ok(Pass { root, pso })
        })
    }
}

/// The variant of the pass that writes the hit distance, compiled and made.
fn make_variant() -> Option<Pass> {
    let host = crate::host::host()?;
    let source = match variant(SOURCE) {
        Ok(source) => source,
        Err(change) => {
            tracing::warn!(change, "DLSS Ray Reconstruction: the rays' distances do not fit the guide decode shader");
            return None;
        }
    };
    let code = match crate::host::compile(&source, s!("decode_guides"), s!("cs_5_1")) {
        Ok(code) => code,
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the pass for the rays' distances did not compile");
            return None;
        }
    };
    match build(&host.device, &code) {
        Ok(pass) => {
            tracing::info!("DLSS Ray Reconstruction: the pass for the rays' distances is made");
            Some(pass)
        }
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the pass for the rays' distances was not made");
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
impl Outputs {
    /// Three textures of eight bytes a pixel.
    fn bytes(&self) -> u64 {
        u64::from(self.size[0]) * u64::from(self.size[1]) * 8 * 3
    }
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Outputs {}
// SAFETY: as above.
unsafe impl Sync for Outputs {}

static OUTPUTS: Mutex<Option<Arc<Outputs>>> = Mutex::new(None);
pub(crate) struct Heaps(Vec<ID3D12DescriptorHeap>);
impl Heaps {
    pub(crate) const fn new() -> Self {
        Heaps(Vec::new())
    }
}
// SAFETY: as above.
unsafe impl Send for Heaps {}
static HEAP_RING: Mutex<Heaps> = Mutex::new(Heaps::new());
static NEXT_HEAP: AtomicUsize = AtomicUsize::new(0);
/// The variant's own ring of heaps (its views are more).
static HIT_HEAPS: Mutex<Heaps> = Mutex::new(Heaps::new());
static HIT_NEXT_HEAP: AtomicUsize = AtomicUsize::new(0);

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

/// The format a G-buffer target's bytes are read in as they are.
pub(crate) fn plain_format(target: &ID3D12Resource) -> DXGI_FORMAT {
    // SAFETY: a live resource.
    view_format(unsafe { target.GetDesc() }.Format, false)
}

/// The root constants: the size, then the camera's axes in the world (the
/// columns of the row-vector world-to-view matrix) with the clip scales.
pub(super) fn constants(size: [u32; 2], [to_view, to_clip]: &[[[f32; 4]; 4]; 2]) -> [u32; CONSTANTS] {
    let column = |j: usize| [to_view[0][j], to_view[1][j], to_view[2][j]];
    let [r, u, b] = [column(0), column(1), column(2)];
    let f = [r[0], r[1], r[2], to_clip[0][0], u[0], u[1], u[2], to_clip[1][1], b[0], b[1], b[2], 0.0].map(f32::to_bits);
    let mut words = [0; CONSTANTS];
    words[0] = size[0];
    words[1] = size[1];
    words[4..].copy_from_slice(&f);
    words
}

/// What a decode gives an evaluation: the guides, shared by the frames of one size, and what this
/// frame has besides.
pub(crate) struct Decoded {
    outputs: Arc<Outputs>,
    /// How far the reflections' rays went, for NGX, by the copies `given` ([`hit`]).
    pub(crate) hit: Option<Arc<hit::Target>>,
    pub(crate) given: hit::Given,
    /// The frame's water, where its overlay wrote it over the guides.
    pub(super) water: Option<Arc<Slot<water::Kept>>>,
    /// The motion vectors of what the reflections show, for NGX ([`super::motion`]).
    pub(crate) motion: Option<Arc<hit::Target>>,
}

impl Decoded {
    /// The scene's size, the guides' own.
    pub(super) fn size(&self) -> [u32; 2] {
        self.outputs.size
    }
}

impl std::ops::Deref for Decoded {
    type Target = Outputs;
    fn deref(&self) -> &Outputs {
        &self.outputs
    }
}

/// The next of a ring of descriptor heaps of `views` views, made as they are asked for: one is
/// not written again while a frame in flight may still read it.
pub(crate) fn take_heap(
    device: &ID3D12Device,
    ring: &Mutex<Heaps>,
    next: &AtomicUsize,
    views: u32,
) -> Result<ID3D12DescriptorHeap, &'static str> {
    let mut ring = ring.lock().unwrap_or_else(|e| e.into_inner());
    while ring.0.len() < HEAPS {
        // SAFETY: a plain creation.
        let made = unsafe {
            device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: views,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        };
        ring.0.push(made.map_err(|_| "no descriptor heap for the guide decode")?);
    }
    Ok(ring.0[next.fetch_add(1, Ordering::Relaxed) % HEAPS].clone())
}

/// The guides' textures for a `size` scene, made if there are none of that size.
fn outputs_for(device: &ID3D12Device, size: [u32; 2]) -> Result<Arc<Outputs>, &'static str> {
    let mut slot = OUTPUTS.lock().unwrap_or_else(|e| e.into_inner());
    match slot.as_ref().filter(|o| o.size == size) {
        Some(o) => Ok(o.clone()),
        None => {
            let made = Arc::new(Outputs {
                size,
                albedo: output(device, size)?,
                normal_roughness: output(device, size)?,
                specular: output(device, size)?,
            });
            // The old ones go once the lists that named them have run.
            *slot = Some(made.clone());
            Ok(made)
        }
    }
}

/// Lets go of the guides' textures (some 40 MB at 1707x960, 200 MB at 3840x2160), if they are
/// held: made again by the next frame that is decoded. A list that names them holds its own
/// share, so they go once the lists that name them have run.
pub(super) fn release() {
    let old = OUTPUTS.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(old) = old {
        let mb = old.bytes() >> 20;
        drop(old);
        tracing::info!(mb, "DLSS Ray Reconstruction: not in use, the memory of its guides is given back");
    }
}

/// A shader view of a whole texture of `format`.
pub(crate) fn srv(format: DXGI_FORMAT) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
    }
}

/// An unordered access view of a whole texture of `format`.
pub(crate) fn uav(format: DXGI_FORMAT) -> D3D12_UNORDERED_ACCESS_VIEW_DESC {
    D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    }
}

/// Records the decode of `inputs` (host textures of the albedo, normals and
/// specular targets, readable by a compute shader) into `list` for a `size`
/// scene. Leaves the list's heaps, root signature and pipeline changed: the
/// caller restores the title's. The outputs are in [`READ`] and held by
/// `list`.
///
/// With `given` (copies of how far the reflections' rays went, which [`hit::for_upscale`] gives only
/// with the switch on) the pass is the variant that also writes that distance, if it is made and
/// has a texture; else, with the reason said, the pass that always was.
pub(crate) fn record(
    list: &crate::host::HostList,
    inputs: [&ID3D12Resource; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    camera: &[[[f32; 4]; 4]; 2],
    given: hit::Given,
) -> Result<Decoded, &'static str> {
    let pass = pass().ok_or("the guide decode pass is not made yet")?;
    crate::cardzones::own(list, "layer: Ray Reconstruction's guides");
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let outputs = outputs_for(device, size)?;
    if given.any() {
        match variant_pass().ok_or("the pass for them is not made").and_then(|variant| {
            record_hit(list, variant, inputs, albedo_srgb, size, camera, &outputs, &given)
        }) {
            Ok(distance) => return Ok(Decoded { outputs, hit: Some(distance), given, water: None, motion: None }),
            // Nothing was recorded: the pass as it was, with no distance for NGX.
            Err(why) => hit::lacks(why),
        }
    }
    let heap = take_heap(device, &HEAP_RING, &NEXT_HEAP, VIEWS)?;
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
            let desc = srv(view_format(input.GetDesc().Format, i == 0 && albedo_srgb));
            device.CreateShaderResourceView(Some(*input), Some(&desc), at(i));
        }
        for (i, out) in outs.iter().enumerate() {
            device.CreateUnorderedAccessView(Some(*out), None::<&ID3D12Resource>, Some(&uav(DXGI_FORMAT_R16G16B16A16_FLOAT)), at(3 + i));
        }
        let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, READ, unordered)));
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, CONSTANTS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, unordered, READ)));
    }
    list.keep(&heap);
    list.hold(Box::new(outputs.clone()));
    Ok(Decoded { outputs, hit: None, given: hit::Given::default(), water: None, motion: None })
}

/// [`record`] with the variant that writes the hit distance too. An error comes before anything
/// is recorded.
#[allow(clippy::too_many_arguments)] // the pass's own, and what the variant adds
fn record_hit(
    list: &crate::host::HostList,
    variant: &Pass,
    inputs: [&ID3D12Resource; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    camera: &[[[f32; 4]; 4]; 2],
    outputs: &Arc<Outputs>,
    given: &hit::Given,
) -> Result<Arc<hit::Target>, &'static str> {
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let distance = hit::output(device, size)?;
    let heap = take_heap(device, &HIT_HEAPS, &HIT_NEXT_HEAP, HIT_VIEWS)?;
    let words = constants(size, camera);
    let outs = [&outputs.albedo, &outputs.normal_roughness, &outputs.specular, &distance.texture];
    let l = &list.list;
    let rays = given.scene().map(|copied| (&copied.of, copied.kind.format));
    // SAFETY: an open list; views of live textures (the copy and the distance are held by the
    // list below) in a heap no frame in flight reads (taken in turn); the outputs go from READ to
    // unordered access and back around the dispatch; the copy rests in a state a compute shader
    // reads.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
        for (i, input) in inputs.iter().enumerate() {
            let desc = srv(view_format(input.GetDesc().Format, i == 0 && albedo_srgb));
            device.CreateShaderResourceView(Some(*input), Some(&desc), at(i));
        }
        // (No copy: a null view, of no size.)
        let format = rays.map_or(DXGI_FORMAT_R16G16B16A16_FLOAT, |r| r.1);
        device.CreateShaderResourceView(rays.map(|r| r.0), Some(&srv(format)), at(3));
        for (i, out) in outs.iter().enumerate() {
            let format = if i == 3 { DXGI_FORMAT_R16_FLOAT } else { DXGI_FORMAT_R16G16B16A16_FLOAT };
            device.CreateUnorderedAccessView(Some(*out), None::<&ID3D12Resource>, Some(&uav(format)), at(4 + i));
        }
        let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, READ, unordered)));
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&variant.root);
        l.SetPipelineState(&variant.pso);
        l.SetComputeRoot32BitConstants(0, CONSTANTS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, unordered, READ)));
    }
    list.keep(&heap);
    list.hold(Box::new(outputs.clone()));
    list.hold(Box::new(distance.clone()));
    list.hold(Box::new(given.clone()));
    Ok(distance)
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

    /// What was held after ray reconstruction stopped stayed on the card for the run. (Turns the
    /// upscaler asked for to the title's own for the reset, and back.)
    #[test]
    #[ignore = "requires D3D12 (device test)"]
    fn the_guides_go_once_ray_reconstruction_does_not_answer() {
        let host = crate::host::host().expect("a D3D12 device");
        let held = || OUTPUTS.lock().unwrap().is_some();
        let list_share = outputs_for(&host.device, [64, 32]).unwrap();
        assert!(held());
        super::super::idle();
        assert!(!held(), "turned off while DLSS runs");
        assert_eq!(Arc::strong_count(&list_share), 1, "a list that names them keeps its own share");
        let again = outputs_for(&host.device, [64, 32]).unwrap();
        assert!(held() && !Arc::ptr_eq(&again, &list_share));
        crate::dlss::ask_upscaler(Some(crate::dlss::OWN));
        crate::dlss::resetting();
        assert!(!held(), "another upscaler took over at the title's frame reset");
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

    #[test]
    fn the_pass_that_always_was_has_nothing_of_the_hit_distance() {
        for word in ["hit", "g_rays", "ray_distance", "FAR"] {
            assert!(!SOURCE.contains(word), "{word}");
        }
        assert!(SOURCE.contains("num32BitConstants=16"));
    }

    #[test]
    fn the_variant_changes_each_place_once_and_compiles() {
        let text = variant(SOURCE).expect("every change applies exactly once");
        assert_ne!(text, SOURCE);
        for (before, _) in VARIANT {
            assert_eq!(SOURCE.matches(before).count(), 1, "{before}");
        }
        assert!(text.contains("went = ray_distance(g_rays, id.xy, false);"));
        assert_eq!(text.matches("o_hit[id.xy] = ").count(), 2, "the sky's, and a surface's");
        if let Err(e) = crate::host::compile(&text, s!("decode_guides"), s!("cs_5_1")) {
            panic!("{e}");
        }
        // A source the variant was not written for is refused, not half-changed.
        assert!(variant("float4 right_sx;").is_err());
        assert!(variant(&SOURCE.replace("[RootSignature(ROOT)]\n", "")).is_err());
        assert!(variant(&format!("{SOURCE}{SOURCE}")).is_err());
    }

    use super::super::software::{Gpu, pack_normal, to_half, warp};

    const RGBA8: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
    const RGBA16F: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
    const LOST: f32 = 65504.0;

    /// The pass compiled of `text`, whose entry point is `entry`.
    fn pass_of(gpu: &Gpu, text: &str, entry: windows::core::PCSTR) -> Pass {
        let code = crate::host::compile(text, entry, s!("cs_5_1")).unwrap_or_else(|e| panic!("{e}"));
        build(&gpu.device, &code).unwrap()
    }

    /// A camera at the origin that looks down the world's -z.
    fn camera() -> [[[f32; 4]; 4]; 2] {
        let mut to_view = [[0.0f32; 4]; 4];
        (0..3).for_each(|i| to_view[i][i] = 1.0);
        let mut to_clip = [[0.0f32; 4]; 4];
        (to_clip[0][0], to_clip[1][1]) = (1.0, 1.0);
        [to_view, to_clip]
    }

    /// A copy of the rays' distances of `size` in red, in the title's format.
    fn rays(gpu: &mut Gpu, size: [u32; 2], went: impl Fn(u32, u32) -> f32) -> ID3D12Resource {
        let texels = (0..size[0] * size[1]).flat_map(|i| {
            let bits = to_half(went(i % size[0], i / size[0]));
            [bits as u8, (bits >> 8) as u8, 0, 0, 0, 0, 0, 0]
        });
        gpu.input(size, RGBA16F, 8, &texels.collect::<Vec<u8>>())
    }

    const N: u32 = 16;

    /// Runs the variant on the software adapter over a scene of 16 by 16: smooth surfaces, a rough
    /// row (12) and the sky below it. By pixel, the albedo's red and the distance given. `None`
    /// without the adapter; `copied`: the size of the copy of the rays, and what it holds.
    fn run_variant(copied: Option<([u32; 2], &dyn Fn(u32, u32) -> f32)>) -> Option<Vec<[f32; 2]>> {
        let size = [N, N];
        let mut gpu = warp()?;
        let pass = pass_of(&gpu, &variant(SOURCE).unwrap(), s!("decode_guides"));
        let [x, y, z] = pack_normal([0.0, 0.0, 1.0]);
        let mut target = |drawn: [u8; 4], rough: [u8; 4]| {
            let texels = (0..N * N).flat_map(|i| match i / N {
                0..12 => drawn,
                12 => rough,
                _ => [0; 4],
            });
            gpu.input(size, RGBA8, 4, &texels.collect::<Vec<u8>>())
        };
        let albedo = target([128, 128, 128, 255], [128, 128, 128, 255]);
        let normals = target([230, x, y, z], [26, x, y, z]);
        let specular = target([100, 100, 100, 255], [100, 100, 100, 255]);
        let rays = copied.map(|(size, went)| rays(&mut gpu, size, went));
        let inputs = [(Some(&albedo), RGBA8), (Some(&normals), RGBA8), (Some(&specular), RGBA8), (rays.as_ref(), RGBA16F)];
        let words = constants(size, &camera());
        let outputs = [RGBA16F, RGBA16F, RGBA16F, DXGI_FORMAT_R16_FLOAT];
        let written = gpu.dispatch(&pass, &words, size, &inputs, &outputs);
        Some(written[0].iter().zip(&written[3]).map(|(a, d)| [a[0], d[0]]).collect())
    }

    #[test]
    fn on_the_software_adapter_each_pixel_has_its_own_ray_s_distance_or_the_nearest_one_s() {
        let half = |x: u32, y: u32| match (x, y) {
            // The filter's sign says nothing, a lost ray has 10000, of either sign.
            (0, _) => -(2.0 + y as f32),
            (1, 0) => 10000.0,
            (1, 1) => -10000.0,
            // No ray here: the one to the left counts first, then the right, above, below.
            (3, 3) => 0.0,
            (5, 2) => f32::NAN,
            (2..=4, 3) | (3, 2 | 4) => (x * 10 + y) as f32,
            _ => 5.0,
        };
        let Some(got) = run_variant(Some(([8, 8], &half))) else {
            eprintln!("no WARP adapter: not tested");
            return;
        };
        let at = |x: u32, y: u32| got[(y * N + x) as usize][1];
        for y in 0..12 {
            assert_eq!(at(0, y), 2.0 + (y / 2) as f32, "row {y}: the distance, not its sign");
            assert_eq!(at(1, y), at(0, y), "a texel of the copy is 2 x 2 pixels");
        }
        assert_eq!((at(2, 0), at(2, 2)), (LOST, LOST), "found nothing");
        assert_eq!(at(6, 6), 23.0, "the nearest one that has a ray: to the left");
        assert_eq!(at(11, 5), 5.0, "a value that is none counts as no ray");
        for x in 0..N {
            assert_eq!(at(x, 12), 0.0, "the title sends no ray for a rough surface");
            assert_eq!(at(x, 15), LOST, "the sky");
        }
        // The guides are still written: a drawn pixel's albedo as it was, the sky's neutral.
        assert!((got[0][0] - 128.0 / 255.0).abs() < 2e-3, "{}", got[0][0]);
        assert_eq!(got[(15 * N) as usize][0], 0.5);
        // A copy of the screen's own size: a texel a pixel. None: no distance.
        let got = run_variant(Some(([N, N], &|x, y| (1 + x + y) as f32))).unwrap();
        assert!((0..N * 12).all(|i| got[i as usize][1] == (1 + i % N + i / N) as f32));
        let got = run_variant(None).unwrap();
        assert!((0..N * 12).all(|i| got[i as usize][1] == 0.0));
        // Nor where no ray was sent for anything near.
        let got = run_variant(Some(([8, 8], &|_, _| 0.0))).unwrap();
        assert!((0..N * 12).all(|i| got[i as usize][1] == 0.0));
    }

    /// The overlay over a scene of 16 by 16 on the software adapter: the water's depth copied from
    /// the first plane of a depth texture with stencil, as the title's is, and the guides read
    /// back (the albedo's red, the normal's z and roughness, the specular's red, the distance), all
    /// 0.25 before it. `None` without the adapter.
    fn run_water(near: impl Fn(u32, u32) -> (u8, f32, f32), went: Option<&dyn Fn(u32, u32) -> f32>) -> Option<Vec<[f32; 5]>> {
        let size = [N, N];
        let mut gpu = warp()?;
        let pass = pass_of(&gpu, &water::source().unwrap(), s!("water_guides"));
        let cells: Vec<(u8, f32, f32)> = (0..N * N).map(|i| near(i % N, i / N)).collect();
        // The normal along z in 12 and 12 bits (0x800 twice), then six bits of roughness.
        let surface: Vec<u8> = cells.iter().flat_map(|c| [0x00, 0x08, 0x80, c.0]).collect();
        let floats = |pick: fn(&(u8, f32, f32)) -> f32| cells.iter().flat_map(|c| pick(c).to_le_bytes()).collect::<Vec<u8>>();
        let surface = gpu.input(size, RGBA8, 4, &surface);
        let water_depth = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &floats(|c| c.1));
        let scene_depth = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &floats(|c| c.2));
        let rays = went.map(|went| rays(&mut gpu, [N / 2, N / 2], went));
        // There and back through a depth texture with stencil: the copy the keeping makes.
        let stencil = gpu.texture(
            size,
            DXGI_FORMAT_R32G8X24_TYPELESS,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        let kept = gpu.texture(size, DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        // SAFETY: an open list of ours; live textures of ours of one size.
        unsafe {
            let l = &gpu.list;
            let moved = |t: &ID3D12Resource, from, to| l.ResourceBarrier(&[crate::host::transition(t, from, to)]);
            moved(&water_depth, READ, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyTextureRegion(&water::whole(&stencil), 0, 0, 0, &water::whole(&water_depth), None);
            moved(&stencil, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyTextureRegion(&water::whole(&kept), 0, 0, 0, &water::whole(&stencil), None);
            moved(&kept, D3D12_RESOURCE_STATE_COPY_DEST, READ);
        }
        let float = DXGI_FORMAT_R32_FLOAT;
        let inputs = [(Some(&surface), RGBA8), (Some(&kept), float), (Some(&scene_depth), float), (rays.as_ref(), RGBA16F)];
        let words = constants(size, &camera());
        let outputs = [RGBA16F, RGBA16F, RGBA16F, DXGI_FORMAT_R16_FLOAT];
        let w = gpu.dispatch(&pass, &words, size, &inputs, &outputs);
        Some((0..w[0].len()).map(|i| [w[0][i][0], w[1][i][2], w[1][i][3], w[2][i][0], w[3][i][0]]).collect())
    }

    /// By rows: water in front of the ground, at the very depth the scene holds, behind it, with no
    /// roughness (nothing drawn there), at no depth, and in front of the sky.
    fn waters(_: u32, y: u32) -> (u8, f32, f32) {
        match y {
            0..3 => (0x15, 0.5, 0.25),
            3..6 => (0x15, 0.5, 0.5),
            6..9 => (0x15, 0.25, 0.5),
            9..11 => (0x00, 0.5, 0.25),
            11..13 => (0x15, 0.0, 0.0),
            // (The two bits over the roughness are something else's.)
            _ => (0xD5, 0.125, 0.0),
        }
    }

    #[test]
    fn on_the_software_adapter_water_is_written_where_it_stands_in_front() {
        let Some(guides) = run_water(waters, None) else {
            eprintln!("no WARP adapter: not tested");
            return;
        };
        for (i, [albedo, z, roughness, specular, went]) in guides.into_iter().enumerate() {
            let y = i / 16;
            if matches!(y, 0..6 | 13..) {
                assert_eq!(albedo, 0.0, "row {y}: no colour of its own");
                assert!((z - 1.0).abs() < 2e-3, "row {y}: the water's normal, {z}");
                assert!((roughness - 21.0 / 63.0).abs() < 2e-3, "row {y}: {roughness}");
                assert!(specular > 0.01 && specular < 0.2, "row {y}: {specular}");
                assert_eq!(went, 0.0, "row {y}: the ground's distance is not the water's");
            } else {
                assert_eq!([albedo, z, roughness, specular, went], [0.25; 5], "row {y}: as the decode left it");
            }
        }
    }

    #[test]
    fn on_the_software_adapter_water_has_the_distance_of_its_own_rays() {
        // By columns of the copy: a distance, below zero for a ray that found nothing, none sent.
        let went = |x: u32, _: u32| match x {
            0..2 => 12.0,
            2..4 => -1.0,
            _ => 0.0,
        };
        let Some(guides) = run_water(waters, Some(&went)) else {
            eprintln!("no WARP adapter: not tested");
            return;
        };
        for (i, guide) in guides.into_iter().enumerate() {
            let (x, y) = (i % 16, i / 16);
            let want = match (y, x) {
                (6..13, _) => 0.25,
                (_, 0..4) => 12.0,
                // (The first column with no ray has the nearest one's: beside it, below zero.)
                (_, 4..10) => LOST,
                _ => 0.0,
            };
            assert_eq!(guide[4], want, "({x}, {y})");
        }
    }
}
