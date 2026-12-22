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
//! ([`variant`]) and used for the frames that have a snapshot of the reflections' hit distance: it
//! writes a fourth output, `DLSSD.SpecularHitDistance`, in metres (a 3x3 filter over the snapshot
//! that stops at another depth or another normal; the sky and lost rays are the far distance). The
//! pass above is the same text and the same objects whether that is on or not.
//!
//! Adapted from a GPL-3.0 port (see docs/credits.md).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::{hit, water};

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
pub(super) const READ: D3D12_RESOURCE_STATES =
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

/// Root constants of the variant: the pass's, then the flags and the depth's planes.
const HIT_CONSTANTS: usize = 20;
/// Views in a heap of the variant: five inputs, then four outputs.
const HIT_VIEWS: u32 = 9;
/// Constant flags of the variant: the depth's planes are known (the filter stops at depth edges);
/// the depth is inverted (1 near).
const FLAG_PLANES: u32 = 1;
const FLAG_INVERTED: u32 = 2;

/// What the variant changes in [`SOURCE`], each once: the text before, and after.
const VARIANT: [(&str, &str); 6] = [
    (
        "RootConstants(num32BitConstants=16, b0), DescriptorTable(SRV(t0, numDescriptors=3), UAV(u0, numDescriptors=3))",
        "RootConstants(num32BitConstants=20, b0), DescriptorTable(SRV(t0, numDescriptors=5), UAV(u0, numDescriptors=4))",
    ),
    ("    uint2 unused;\n", "    uint2 hit_size;    // the active region of the hit distance snapshot\n"),
    (
        "    float4 back;       // camera back in the world (it looks down -back)\n};",
        concat!(
            "    float4 back;       // camera back in the world (it looks down -back)\n",
            "    uint flags;        // bit 0: the depth's planes are known, bit 1: the depth is inverted\n",
            "    float near_plane;\n",
            "    float far_plane;   // 0: none (infinite)\n",
            "    uint padding;\n};"
        ),
    ),
    (
        "RWTexture2D<float4> o_specular : register(u2);\n",
        concat!(
            "RWTexture2D<float4> o_specular : register(u2);\n",
            "// The reflections' hit distance: the snapshot of its active region (signed metres in red),\n",
            "// the scene's depth, and the distance for NGX.\n",
            "Texture2D<float4> g_hit : register(t3);\n",
            "Texture2D<float4> g_depth : register(t4);\n",
            "RWTexture2D<float> o_hit : register(u3);\n"
        ),
    ),
    (
        "        o_specular[id.xy] = float4(0.0, 0.0, 0.0, 1.0);\n        return;\n",
        "        o_specular[id.xy] = float4(0.0, 0.0, 0.0, 1.0);\n        o_hit[id.xy] = max_hit();\n        return;\n",
    ),
    (
        "    o_specular[id.xy] = float4(saturate(environment_brdf(f0, roughness, n_dot_v)), 1.0);\n}",
        "    o_specular[id.xy] = float4(saturate(environment_brdf(f0, roughness, n_dot_v)), 1.0);\n    o_hit[id.xy] = hit_distance(id.xy, normal, roughness);\n}",
    ),
];

/// Where the filter goes in the variant: in front of the entry point.
const ENTRY: &str = "[RootSignature(ROOT)]\n";

/// The hit distance's filter, set in front of the entry point of the variant.
const HIT_HLSL: &str = r#"// Linear depth of a depth value, to tell one surface from another (not exact: only compared).
float linear_depth(float d)
{
    float rz = (flags & 2u) != 0u ? d : 1.0 - d;
    if (!(rz > 1e-6) || !isfinite(rz))
        return 0.0;
    return far_plane > 0.0 ? near_plane * far_plane / (near_plane + rz * (far_plane - near_plane)) : near_plane / rz;
}

// What is given for a ray that went nowhere (the title stores 10000 for it) and for the sky.
float max_hit()
{
    return far_plane > 1.0 ? min(far_plane, 1000.0) : 1000.0;
}

// The distance for NGX at `id` of a surface with `normal` and `roughness`: the snapshot's texels
// around its pixel (3x3, the centre weighted 4, the sides 2, the corners 1), a neighbour left out
// where its depth is another surface's (over 4% of the centre's, and at least 8 cm), where it
// holds no surface, or where its normal is over 25 degrees off. A rough surface has none (0).
// A ray that went nowhere is not averaged in: the centre's makes the far distance, and so do
// the neighbours' kept where no ray found anything.
float hit_distance(uint2 id, float3 normal, float roughness)
{
    float far_hit = max_hit();
    if (!(roughness < 0.85))
        return 0.0;
    int2 hit_max = int2(hit_size) - 1;
    int2 full_max = int2(size) - 1;
    int2 hc = clamp(int2(floor((float2(id) + 0.5) / float2(size) * float2(hit_size))), int2(0, 0), hit_max);
    bool with_planes = (flags & 1u) != 0u;
    float zc = with_planes ? linear_depth(g_depth[id].x) : 0.0;
    float eps = zc > 0.0 ? max(zc * 0.04, 0.08) : 1e9;
    float sum = 0.0;
    float weights = 0.0;
    bool centre_lost = false;
    uint lost = 0u;
    [unroll] for (int dy = -1; dy <= 1; ++dy)
    {
        [unroll] for (int dx = -1; dx <= 1; ++dx)
        {
            int2 q = hc + int2(dx, dy);
            if (any(q < int2(0, 0)) || any(q > hit_max))
                continue;
            float raw = g_hit.Load(int3(q, 0)).x;
            float d = abs(raw);
            if (!isfinite(raw) || d <= 0.001)
                continue;
            if (dx != 0 || dy != 0)
            {
                int2 dq = clamp(int2(((2u * uint2(q) + 1u) * size - 1u) / (2u * hit_size)), int2(0, 0), full_max);
                if (zc > 0.0)
                {
                    float zq = linear_depth(g_depth.Load(int3(dq, 0)).x);
                    if (zq <= 0.0 || abs(zq - zc) > eps)
                        continue;
                }
                float4 aq = g_albedo.Load(int3(dq, 0));
                float4 nq = g_normal.Load(int3(dq, 0));
                float4 sq = g_specular.Load(int3(dq, 0));
                if (!any(aq.rgb) && !any(nq) && !any(sq.rgb))
                    continue;
                if (dot(normal, unpack_normal(nq.gba)) < 0.90)
                    continue;
            }
            if (d >= 9999.0)
            {
                if (dx == 0 && dy == 0)
                    centre_lost = true;
                lost += 1u;
                continue;
            }
            float w = (dx == 0 && dy == 0) ? 4.0 : ((dx == 0 || dy == 0) ? 2.0 : 1.0);
            sum += w * clamp(d, 0.05, far_hit);
            weights += w;
        }
    }
    if (centre_lost)
        return far_hit;
    if (weights > 0.0)
        return clamp(sum / weights, 0.05, far_hit);
    return lost > 0u ? far_hit : 0.0;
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
    Ok(text.replacen(ENTRY, &format!("{HIT_HLSL}{ENTRY}"), 1))
}

/// The root constants of the variant: the pass's ([`constants`]) with the snapshot's active size
/// where the pass has two unused words, then the flags and the depth's planes.
fn hit_constants(
    size: [u32; 2],
    camera: &[[[f32; 4]; 4]; 2],
    active: [u32; 2],
    planes: Option<[f32; 2]>,
    inverted: bool,
) -> [u32; HIT_CONSTANTS] {
    let base = constants(size, camera);
    let mut words = [0; HIT_CONSTANTS];
    words[..CONSTANTS].copy_from_slice(&base);
    words[2..4].copy_from_slice(&active);
    words[CONSTANTS] = if planes.is_some() { FLAG_PLANES } else { 0 } | if inverted { FLAG_INVERTED } else { 0 };
    let [near, far] = planes.unwrap_or([0.0, 0.0]);
    words[CONSTANTS + 1] = near.to_bits();
    words[CONSTANTS + 2] = far.to_bits();
    words
}

pub(super) struct Pass {
    pub(super) root: ID3D12RootSignature,
    pub(super) pso: ID3D12PipelineState,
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
            })
            .is_err()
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
pub(super) fn build(device: &ID3D12Device, code: &[u8]) -> windows::core::Result<Pass> {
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
            tracing::warn!(change, "DLSS Ray Reconstruction: the hit distance filter does not fit the guide decode shader");
            return None;
        }
    };
    let code = match crate::host::compile(&source, s!("decode_guides"), s!("cs_5_1")) {
        Ok(code) => code,
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the hit distance filter did not compile");
            return None;
        }
    };
    match build(&host.device, &code) {
        Ok(pass) => {
            tracing::info!("DLSS Ray Reconstruction: the hit distance filter pass is made");
            Some(pass)
        }
        Err(e) => {
            tracing::warn!(error = %e, "DLSS Ray Reconstruction: the hit distance filter pass was not made");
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
pub(super) struct Heaps(Vec<ID3D12DescriptorHeap>);
impl Heaps {
    pub(super) const fn new() -> Self {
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

/// What a decode gives an evaluation: the guides, shared by the frames of one size, and the hit
/// distance where this frame's has one ([`super::hit`]).
pub(crate) struct Decoded {
    outputs: Arc<Outputs>,
    pub(crate) hit: Option<hit::Used>,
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
pub(super) fn take_heap(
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
pub(super) fn srv(format: DXGI_FORMAT) -> D3D12_SHADER_RESOURCE_VIEW_DESC {
    D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
    }
}

/// An unordered access view of a whole texture of `format`.
pub(super) fn uav(format: DXGI_FORMAT) -> D3D12_UNORDERED_ACCESS_VIEW_DESC {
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
/// With `hit` (this frame's snapshot of the reflections' hit distance and the depth, which
/// [`hit::for_dispatch`] gives only with the switch on) the pass is the variant that also writes
/// the hit distance, if it is made and has a texture; else, with the reason said, the pass
/// that always was.
pub(crate) fn record(
    list: &crate::host::HostList,
    inputs: [&ID3D12Resource; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    camera: &[[[f32; 4]; 4]; 2],
    hit: Option<hit::Given<'_>>,
) -> Result<Decoded, &'static str> {
    let pass = pass().ok_or("the guide decode pass is not made yet")?;
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let outputs = outputs_for(device, size)?;
    if let Some(given) = hit {
        match variant_pass().ok_or("the hit distance filter pass is not made").and_then(|variant| {
            record_hit(list, variant, inputs, albedo_srgb, size, camera, &outputs, &given)
        }) {
            Ok(used) => return Ok(Decoded { outputs, hit: Some(used) }),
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
    Ok(Decoded { outputs, hit: None })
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
    given: &hit::Given<'_>,
) -> Result<hit::Used, &'static str> {
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let distance = hit::output(device, size)?;
    let heap = take_heap(device, &HIT_HEAPS, &HIT_NEXT_HEAP, HIT_VIEWS)?;
    let words = hit_constants(size, camera, given.active, given.planes, given.inverted);
    let outs = [&outputs.albedo, &outputs.normal_roughness, &outputs.specular, &distance.texture];
    let l = &list.list;
    // SAFETY: an open list; views of live textures (the snapshot and the distance are held by the
    // list below) in a heap no frame in flight reads (taken in turn); the outputs go from READ to
    // unordered access and back around the dispatch; the snapshot rests in a state a compute
    // shader reads.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
        for (i, input) in inputs.iter().enumerate() {
            let desc = srv(view_format(input.GetDesc().Format, i == 0 && albedo_srgb));
            device.CreateShaderResourceView(Some(*input), Some(&desc), at(i));
        }
        device.CreateShaderResourceView(Some(&given.snapshot.texture), Some(&srv(DXGI_FORMAT_R16G16B16A16_FLOAT)), at(3));
        device.CreateShaderResourceView(Some(given.depth), Some(&srv(given.depth_format)), at(4));
        for (i, out) in outs.iter().enumerate() {
            let format = if i == 3 { DXGI_FORMAT_R16_FLOAT } else { DXGI_FORMAT_R16G16B16A16_FLOAT };
            device.CreateUnorderedAccessView(Some(*out), None::<&ID3D12Resource>, Some(&uav(format)), at(5 + i));
        }
        let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, READ, unordered)));
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&variant.root);
        l.SetPipelineState(&variant.pso);
        l.SetComputeRoot32BitConstants(0, HIT_CONSTANTS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
        l.ResourceBarrier(&outs.map(|o| crate::host::transition(o, unordered, READ)));
    }
    list.keep(&heap);
    list.hold(Box::new(outputs.clone()));
    list.hold(Box::new(distance.clone()));
    list.hold(Box::new(given.snapshot.clone()));
    Ok(hit::Used::of(distance, given))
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

    use windows::core::Interface;

    #[test]
    fn the_pass_that_always_was_has_nothing_of_the_hit_distance() {
        for word in ["hit", "o_hit", "g_depth", "near_plane", "num32BitConstants=20"] {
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
        assert!(text.contains("o_hit[id.xy] = hit_distance("));
        if let Err(e) = crate::host::compile(&text, s!("decode_guides"), s!("cs_5_1")) {
            panic!("{e}");
        }
        // A source the variant was not written for is refused, not half-changed.
        assert!(variant("float4 right_sx;").is_err());
        assert!(variant(&SOURCE.replace("[RootSignature(ROOT)]\n", "")).is_err());
        assert!(variant(&format!("{SOURCE}{SOURCE}")).is_err());
    }

    /// The members of the constant buffer of `text`, as `(name, first word)` by HLSL's packing (a member
    /// does not straddle a four-word row).
    fn cbuffer_words(text: &str) -> Vec<(String, usize)> {
        let body = text.split("cbuffer Frame").nth(1).unwrap().split("};").next().unwrap();
        let mut at = 0usize;
        let mut out = Vec::new();
        for line in body.lines().map(str::trim).filter(|l| l.contains(';')) {
            let mut parts = line.split(';').next().unwrap().split_whitespace();
            let (Some(kind), Some(name)) = (parts.next(), parts.next()) else { continue };
            let words = match kind {
                "uint2" | "float2" => 2,
                "uint" | "float" => 1,
                "float4" | "uint4" => 4,
                other => panic!("{other}"),
            };
            if at % 4 + words > 4 {
                at = at.next_multiple_of(4);
            }
            out.push((name.to_owned(), at));
            at += words;
        }
        out
    }

    #[test]
    fn the_variants_constants_are_in_the_order_of_its_constant_buffer() {
        let text = variant(SOURCE).unwrap();
        let members = cbuffer_words(&text);
        let at = |name: &str| members.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("{name}")).1;
        assert_eq!(
            members.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            ["size", "hit_size", "right_sx", "up_sy", "back", "flags", "near_plane", "far_plane", "padding"]
        );
        assert_eq!([at("size"), at("hit_size"), at("right_sx"), at("up_sy"), at("back")], [0, 2, 4, 8, 12]);
        assert_eq!([at("flags"), at("near_plane"), at("far_plane"), at("padding")], [16, 17, 18, 19]);
        // The pass's own buffer is the same up to what the variant adds (`unused` is `hit_size`).
        let own = cbuffer_words(SOURCE);
        assert_eq!(own.iter().map(|(_, w)| *w).collect::<Vec<_>>(), [0, 2, 4, 8, 12]);
        assert_eq!(HIT_CONSTANTS, at("padding") + 1);

        let to_view = [[0.0, 0.0, 1.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [12.0, 34.0, 56.0, 1.0]];
        let mut to_clip = [[0.0; 4]; 4];
        to_clip[0][0] = 1.25;
        to_clip[1][1] = 2.5;
        let w = hit_constants([1920, 1080], &[to_view, to_clip], [960, 540], Some([0.1, 1000.0]), true);
        assert_eq!(w[at("size")..][..2], [1920, 1080]);
        assert_eq!(w[at("hit_size")..][..2], [960, 540]);
        assert_eq!(w[at("right_sx") + 3], 1.25f32.to_bits());
        assert_eq!(w[at("up_sy") + 3], 2.5f32.to_bits());
        assert_eq!(w[at("flags")], FLAG_PLANES | FLAG_INVERTED);
        assert_eq!((f32::from_bits(w[at("near_plane")]), f32::from_bits(w[at("far_plane")])), (0.1, 1000.0));
        // The pass's words are the same where the variant keeps them.
        let base = constants([1920, 1080], &[to_view, to_clip]);
        assert_eq!(w[4..CONSTANTS], base[4..]);
        // No planes: no flag; an infinite far plane is 0.
        let w = hit_constants([8, 8], &[to_view, to_clip], [4, 4], None, false);
        assert_eq!((w[at("flags")], w[at("near_plane")], w[at("far_plane")]), (0, 0, 0));
        let w = hit_constants([8, 8], &[to_view, to_clip], [4, 4], hit::planes([0.1, f32::INFINITY]), false);
        assert_eq!((w[at("flags")], f32::from_bits(w[at("far_plane")])), (FLAG_PLANES, 0.0));
    }

    /// The filter's math in Rust, as the shader's (`HIT_HLSL`). Keep the two alike.
    mod model {
        pub(super) struct Scene {
            pub(super) size: [u32; 2],
            pub(super) hit_size: [u32; 2],
            /// Per pixel, as the targets hold them: albedo, normals with smoothness, specular (RGBA8).
            pub(super) albedo: Vec<[u8; 4]>,
            pub(super) normals: Vec<[u8; 4]>,
            pub(super) specular: Vec<[u8; 4]>,
            pub(super) hit: Vec<f32>,
            pub(super) depth: Vec<f32>,
            pub(super) planes: Option<[f32; 2]>,
            pub(super) inverted: bool,
        }

        pub(super) fn unpack_normal(gba: [u8; 3]) -> [f32; 3] {
            let b = gba.map(u32::from);
            let e = [(b[0] | ((b[1] & 0xF) << 8)) as f32, ((b[1] >> 4) | (b[2] << 4)) as f32].map(|v| v / 4095.0 * 2.0 - 1.0);
            let mut n = [e[0], e[1], 1.0 - e[0].abs() - e[1].abs()];
            let t = (-n[2]).clamp(0.0, 1.0);
            n[0] += if n[0] >= 0.0 { -t } else { t };
            n[1] += if n[1] >= 0.0 { -t } else { t };
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            n.map(|v| v / len)
        }

        /// The green, blue and alpha bytes of an octahedral normal, 12 bits a side.
        pub(super) fn pack_normal(n: [f32; 3]) -> [u8; 3] {
            let l1 = n[0].abs() + n[1].abs() + n[2].abs();
            let mut e = [n[0] / l1, n[1] / l1];
            if n[2] < 0.0 {
                let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
                e = [(1.0 - e[1].abs()) * sign(e[0]), (1.0 - e[0].abs()) * sign(e[1])];
            }
            let q = e.map(|v| (((v * 0.5 + 0.5) * 4095.0).round() as u32).min(4095));
            [(q[0] & 0xFF) as u8, (((q[0] >> 8) & 0xF) | ((q[1] & 0xF) << 4)) as u8, (q[1] >> 4) as u8]
        }

        fn linear_depth(s: &Scene, d: f32) -> f32 {
            let Some([near, far]) = s.planes else { return 0.0 };
            let rz = if s.inverted { d } else { 1.0 - d };
            if rz.is_nan() || rz <= 1e-6 || !rz.is_finite() {
                return 0.0;
            }
            if far > 0.0 { near * far / (near + rz * (far - near)) } else { near / rz }
        }

        fn max_hit(s: &Scene) -> f32 {
            match s.planes {
                Some([_, far]) if far > 1.0 => far.min(1000.0),
                _ => 1000.0,
            }
        }

        fn at(s: &Scene, x: u32, y: u32) -> usize {
            (y * s.size[0] + x) as usize
        }

        fn has_surface(s: &Scene, i: usize) -> bool {
            s.albedo[i][..3] != [0; 3] || s.normals[i] != [0; 4] || s.specular[i][..3] != [0; 3]
        }

        /// The hit distance at pixel (x, y), as the shader writes it with the guides: the sky is the
        /// far distance.
        pub(super) fn hit_distance(s: &Scene, x: u32, y: u32) -> f32 {
            let i = at(s, x, y);
            if !has_surface(s, i) {
                return max_hit(s);
            }
            let n = s.normals[i];
            let normal = unpack_normal([n[1], n[2], n[3]]);
            let roughness = 1.0 - f32::from(n[0]) / 255.0;
            let far_hit = max_hit(s);
            if roughness.is_nan() || roughness >= 0.85 {
                return 0.0;
            }
            let hs = s.hit_size.map(|v| v as i32);
            let hc = [
                ((((x as f32 + 0.5) / s.size[0] as f32) * s.hit_size[0] as f32).floor() as i32).clamp(0, hs[0] - 1),
                ((((y as f32 + 0.5) / s.size[1] as f32) * s.hit_size[1] as f32).floor() as i32).clamp(0, hs[1] - 1),
            ];
            let zc = if s.planes.is_some() { linear_depth(s, s.depth[i]) } else { 0.0 };
            let eps = if zc > 0.0 { (zc * 0.04).max(0.08) } else { 1e9 };
            let (mut sum, mut weights, mut centre_lost, mut lost) = (0.0f32, 0.0f32, false, 0u32);
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let q = [hc[0] + dx, hc[1] + dy];
                    if q[0] < 0 || q[1] < 0 || q[0] >= hs[0] || q[1] >= hs[1] {
                        continue;
                    }
                    let raw = s.hit[(q[1] * hs[0] + q[0]) as usize];
                    let d = raw.abs();
                    if !raw.is_finite() || d <= 0.001 {
                        continue;
                    }
                    if dx != 0 || dy != 0 {
                        let dq = [0, 1].map(|a| {
                            let (full, half) = (u64::from(s.size[a]), u64::from(s.hit_size[a]));
                            (((2 * q[a] as u64 + 1) * full - 1) / (2 * half)).min(full - 1) as u32
                        });
                        let j = at(s, dq[0], dq[1]);
                        if zc > 0.0 {
                            let zq = linear_depth(s, s.depth[j]);
                            if zq <= 0.0 || (zq - zc).abs() > eps {
                                continue;
                            }
                        }
                        if !has_surface(s, j) {
                            continue;
                        }
                        let nq = s.normals[j];
                        let m = unpack_normal([nq[1], nq[2], nq[3]]);
                        if normal[0] * m[0] + normal[1] * m[1] + normal[2] * m[2] < 0.90 {
                            continue;
                        }
                    }
                    if d >= 9999.0 {
                        if dx == 0 && dy == 0 {
                            centre_lost = true;
                        }
                        lost += 1;
                        continue;
                    }
                    let w = if dx == 0 && dy == 0 { 4.0 } else if dx == 0 || dy == 0 { 2.0 } else { 1.0 };
                    sum += w * d.clamp(0.05, far_hit);
                    weights += w;
                }
            }
            if centre_lost {
                far_hit
            } else if weights > 0.0 {
                (sum / weights).clamp(0.05, far_hit)
            } else if lost > 0 {
                far_hit
            } else {
                0.0
            }
        }
    }

    use model::Scene;

    /// A 16x16 scene with an 8x8 snapshot: a surface on the left, a tilted one on the right (another
    /// normal), a surface of the left's normal at another depth (right, lower), a rough band, and the sky.
    fn scene(planes: Option<[f32; 2]>, inverted: bool) -> Scene {
        let (w, h) = (16usize, 16usize);
        let mut s = Scene {
            size: [16, 16],
            hit_size: [8, 8],
            albedo: vec![[0; 4]; w * h],
            normals: vec![[0; 4]; w * h],
            specular: vec![[0; 4]; w * h],
            hit: vec![0.0; 64],
            depth: vec![0.0; w * h],
            planes,
            inverted,
        };
        let up = model::pack_normal([0.0, 0.0, 1.0]);
        let tilted = model::pack_normal([0.6, 0.0, 0.8]);
        // Near is 0.5 either way; far is 0.05 reciprocal-wise (as 0.95 not inverted).
        let (near, far) = (0.5, if inverted { 0.05 } else { 0.95 });
        for y in 0..12 {
            for x in 0..w {
                let (normal, depth) = match (x < 8, y < 6) {
                    (true, _) => (up, near),
                    (false, true) => (tilted, near),
                    (false, false) => (up, far),
                };
                let i = y * w + x;
                s.albedo[i] = [128, 128, 128, 255];
                s.normals[i] = [230, normal[0], normal[1], normal[2]];
                s.specular[i] = [100, 100, 100, 255];
                s.depth[i] = depth;
            }
        }
        // A rough band (smoothness 0.1); the rest is the sky (nothing drawn).
        for y in 12..14 {
            for x in 0..w {
                let i = y * w + x;
                s.albedo[i] = [128, 128, 128, 255];
                s.normals[i] = [26, up[0], up[1], up[2]];
                s.specular[i] = [100, 100, 100, 255];
                s.depth[i] = near;
            }
        }
        // Distances exact in half precision: a ramp, a signed one, rays lost, a zero and a NaN.
        for y in 0..8 {
            for x in 0..8 {
                s.hit[y * 8 + x] = 4.0 + x as f32 * 0.25 + y as f32 * 0.5;
            }
        }
        s.hit[8 + 1] = -6.0;
        s.hit[2 * 8 + 2] = 10000.0;
        s.hit[5] = 0.0;
        s.hit[2 * 8 + 6] = f32::NAN;
        s.hit[3 * 8 + 5] = 10000.0;
        for (x, y) in [(0, 4), (1, 4), (0, 5), (1, 5)] {
            s.hit[y * 8 + x] = 10000.0;
        }
        s
    }

    #[test]
    fn the_models_normals_round_trip_and_its_scene_has_the_cases_in_it() {
        for n in [[0.0f32, 0.0, 1.0], [0.6, 0.0, 0.8], [-0.3, 0.5, -0.8124], [1.0, 0.0, 0.0]] {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let n = n.map(|v: f32| v / len);
            let back = model::unpack_normal(model::pack_normal(n));
            let dot: f32 = (0..3).map(|i| n[i] * back[i]).sum();
            assert!(dot > 0.9999, "{n:?} {back:?}");
        }
        let s = scene(Some([0.1, 1000.0]), false);
        let at = |x: u32, y: u32| model::hit_distance(&s, x, y);
        assert_eq!(at(3, 15), 1000.0, "the sky is the far distance");
        assert_eq!(at(3, 12), 0.0, "a rough surface has none");
        assert_eq!(at(4, 4), 1000.0, "the centre texel (2, 2) is lost");
        // Pixel (8, 2) is on the tilted surface, over texel (4, 1): the texels beside it on the other
        // surface (3, y) are left out by their normal, the zero (5, 0) by its value; the others
        // count, the centre 4, the sides 2, the corners 1.
        let want = (4.0 * 5.5 + 2.0 * 5.0 + 2.0 * 6.0 + 2.0 * 5.75 + 6.25) / 11.0;
        assert!((at(8, 2) - want).abs() < 1e-3, "{} {want}", at(8, 2));
        // The corner of texels that were lost: nothing found, the far distance.
        assert_eq!(at(0, 11), 1000.0);
        // Another depth with the same normal is left out only with the planes that tell it.
        let without = scene(None, false);
        assert_ne!(model::hit_distance(&s, 9, 6), model::hit_distance(&without, 9, 6));
    }

    fn half(bits: u16) -> f32 {
        let (sign, exp, frac) = (f32::from(bits >> 15) * -2.0 + 1.0, i32::from((bits >> 10) & 0x1F), f32::from(bits & 0x3FF));
        match exp {
            0 => sign * frac * 2f32.powi(-24),
            31 if frac == 0.0 => sign * f32::INFINITY,
            31 => f32::NAN,
            _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
        }
    }

    /// `v` as half precision bits, for the values that are exact there.
    fn to_half(v: f32) -> u16 {
        if v.is_nan() {
            return 0x7E00;
        }
        if v == 0.0 {
            return 0;
        }
        let sign: u16 = if v < 0.0 { 0x8000 } else { 0 };
        let m = v.abs();
        let exp = m.log2().floor() as i32;
        assert!((-14..=15).contains(&exp), "{v}");
        let bits = sign | (((exp + 15) as u16) << 10) | (((m / 2f32.powi(exp) - 1.0) * 1024.0).round() as u16);
        assert_eq!(half(bits), v, "{v} is not exact in half precision");
        bits
    }

    /// The software adapter, with a list of ours to record into.
    struct Gpu {
        device: ID3D12Device,
        queue: ID3D12CommandQueue,
        list: ID3D12GraphicsCommandList,
        /// Kept alive with the list that records into it, and the upload buffers until the run.
        _allocator: ID3D12CommandAllocator,
        keep: Vec<ID3D12Resource>,
    }

    fn warp() -> Option<Gpu> {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory4};
        // SAFETY: plain creation calls on the software adapter, where there is one.
        unsafe {
            let factory: IDXGIFactory4 = CreateDXGIFactory2(Default::default()).ok()?;
            let adapter = factory.EnumWarpAdapter::<IDXGIAdapter>().ok()?;
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&adapter, windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
            let device = device?;
            let queue = device
                .CreateCommandQueue::<ID3D12CommandQueue>(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .ok()?;
            let allocator = device.CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
            let list = device
                .CreateCommandList::<_, _, ID3D12GraphicsCommandList>(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None::<&ID3D12PipelineState>)
                .ok()?;
            Some(Gpu { device, queue, list, _allocator: allocator, keep: Vec::new() })
        }
    }

    impl Gpu {
        fn buffer(&mut self, bytes: u64, kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: a plain creation into our own out value.
            unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.unwrap();
            made.unwrap()
        }

        fn texture(&mut self, size: [u32; 2], format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(size[0]),
                Height: size[1],
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: flags,
                ..Default::default()
            };
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: a plain creation into our own out value.
            unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.unwrap();
            made.unwrap()
        }

        /// A texture of `format` holding `bytes` (`bpp` a pixel), readable by a compute shader.
        fn input(&mut self, size: [u32; 2], format: DXGI_FORMAT, bpp: usize, bytes: &[u8]) -> ID3D12Resource {
            assert_eq!(bytes.len(), size[0] as usize * size[1] as usize * bpp);
            let texture = self.texture(size, format, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
            let pitch = (size[0] as usize * bpp).next_multiple_of(256);
            let upload = self.buffer((pitch * size[1] as usize) as u64, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
            // SAFETY: the buffer is mapped for its own length, written inside it, unmapped; the
            // copy is of resources of ours that live through the run.
            unsafe {
                let mut at = std::ptr::null_mut();
                upload.Map(0, None, Some(&mut at)).unwrap();
                for (y, row) in bytes.chunks(size[0] as usize * bpp).enumerate() {
                    std::ptr::copy_nonoverlapping(row.as_ptr(), at.cast::<u8>().add(y * pitch), row.len());
                }
                upload.Unmap(0, None);
                let src = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&upload),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: format,
                                Width: size[0],
                                Height: size[1],
                                Depth: 1,
                                RowPitch: pitch as u32,
                            },
                        },
                    },
                };
                let dst = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                self.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
                self.list.ResourceBarrier(&[crate::host::transition(&texture, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
            }
            self.keep.push(upload);
            texture
        }

        /// Closes the list, runs it and waits for it.
        fn run(&mut self) {
            // SAFETY: the list is closed, run and waited for on a fence and an event of ours.
            unsafe {
                self.list.Close().unwrap();
                let fence = self.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE).unwrap();
                let lists = [Some(self.list.cast::<ID3D12CommandList>().unwrap())];
                self.queue.ExecuteCommandLists(&lists);
                self.queue.Signal(&fence, 1).unwrap();
                let event = windows::Win32::System::Threading::CreateEventW(None, false, false, windows::core::PCWSTR::null()).unwrap();
                fence.SetEventOnCompletion(1, event).unwrap();
                windows::Win32::System::Threading::WaitForSingleObject(event, 60_000);
                let _ = windows::Win32::Foundation::CloseHandle(event);
                assert_eq!(fence.GetCompletedValue(), 1, "the work did not finish");
            }
        }
    }

    /// Runs the variant on the software adapter over `scene`: the hit distance it writes per pixel,
    /// and the albedo guide's red (the guides are still written). `None` without the adapter.
    fn run_variant(scene: &Scene) -> Option<(Vec<f32>, Vec<f32>)> {
        let mut gpu = warp()?;
        let text = variant(SOURCE).unwrap();
        let code = crate::host::compile(&text, s!("decode_guides"), s!("cs_5_1")).unwrap();
        let pass = build(&gpu.device, &code).unwrap();
        let [w, h] = scene.size;
        let bytes = |v: &[[u8; 4]]| v.iter().flatten().copied().collect::<Vec<u8>>();
        let albedo = gpu.input(scene.size, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &bytes(&scene.albedo));
        let normals = gpu.input(scene.size, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &bytes(&scene.normals));
        let specular = gpu.input(scene.size, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &bytes(&scene.specular));
        let hit_bytes: Vec<u8> = scene
            .hit
            .iter()
            .flat_map(|&v| {
                let bits = to_half(v);
                [bits as u8, (bits >> 8) as u8, 0, 0, 0, 0, 0, 0]
            })
            .collect();
        let hit = gpu.input(scene.hit_size, DXGI_FORMAT_R16G16B16A16_FLOAT, 8, &hit_bytes);
        let depth_bytes: Vec<u8> = scene.depth.iter().flat_map(|v| v.to_le_bytes()).collect();
        let depth = gpu.input(scene.size, DXGI_FORMAT_R32_FLOAT, 4, &depth_bytes);
        let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let mut outs: Vec<ID3D12Resource> =
            (0..3).map(|_| gpu.texture(scene.size, DXGI_FORMAT_R16G16B16A16_FLOAT, flags, unordered)).collect();
        outs.push(gpu.texture(scene.size, DXGI_FORMAT_R16_FLOAT, flags, unordered));
        let camera = {
            let mut to_view = [[0.0f32; 4]; 4];
            let mut to_clip = [[0.0f32; 4]; 4];
            for i in 0..3 {
                to_view[i][i] = 1.0;
            }
            to_clip[0][0] = 1.0;
            to_clip[1][1] = 1.0;
            [to_view, to_clip]
        };
        let words = hit_constants(scene.size, &camera, scene.hit_size, scene.planes, scene.inverted);
        // SAFETY: an open list of ours; views of our live textures in a heap of ours; buffers that
        // live through the run.
        unsafe {
            let heap = gpu
                .device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: HIT_VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            let step = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let cpu = heap.GetCPUDescriptorHandleForHeapStart();
            let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
            let formats = [
                DXGI_FORMAT_R8G8B8A8_UNORM,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                DXGI_FORMAT_R16G16B16A16_FLOAT,
                DXGI_FORMAT_R32_FLOAT,
            ];
            for (i, texture) in [&albedo, &normals, &specular, &hit, &depth].into_iter().enumerate() {
                gpu.device.CreateShaderResourceView(texture, Some(&srv(formats[i])), at(i));
            }
            for (i, out) in outs.iter().enumerate() {
                let format = if i == 3 { DXGI_FORMAT_R16_FLOAT } else { DXGI_FORMAT_R16G16B16A16_FLOAT };
                gpu.device.CreateUnorderedAccessView(out, None::<&ID3D12Resource>, Some(&uav(format)), at(5 + i));
            }
            let l = gpu.list.clone();
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&pass.root);
            l.SetPipelineState(&pass.pso);
            l.SetComputeRoot32BitConstants(0, HIT_CONSTANTS as u32, words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
            l.Dispatch(w.div_ceil(GROUP), h.div_ceil(GROUP), 1);
            // The outputs into buffers, rows of 256 bytes at least.
            let mut readbacks = Vec::new();
            for (i, out) in outs.iter().enumerate() {
                let (bpp, format) = if i == 3 { (2, DXGI_FORMAT_R16_FLOAT) } else { (8, DXGI_FORMAT_R16G16B16A16_FLOAT) };
                let pitch = (w as usize * bpp).next_multiple_of(256);
                let readback = gpu.buffer((pitch * h as usize) as u64, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
                l.ResourceBarrier(&[crate::host::transition(out, unordered, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                let dst = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&readback),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: w, Height: h, Depth: 1, RowPitch: pitch as u32 },
                        },
                    },
                };
                let src = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(out),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
                };
                l.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
                readbacks.push((readback, pitch, bpp));
            }
            gpu.run();
            let read = |(buffer, pitch, bpp): &(ID3D12Resource, usize, usize)| -> Vec<f32> {
                let mut at = std::ptr::null_mut();
                buffer.Map(0, None, Some(&mut at)).unwrap();
                let mut out = Vec::new();
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let p = at.cast::<u8>().add(y * pitch + x * bpp);
                        out.push(half(u16::from(*p) | (u16::from(*p.add(1)) << 8)));
                    }
                }
                buffer.Unmap(0, None);
                out
            };
            Some((read(&readbacks[3]), read(&readbacks[0])))
        }
    }

    /// The overlay over a scene of 16 by 16 on the software adapter: the water's depth copied from
    /// the first plane of a depth texture with stencil, as the title's is, and the guides read
    /// back (the albedo's red, the normal's z and roughness, the specular's red). `None` without
    /// the adapter.
    fn run_water(near: impl Fn(u32, u32) -> (u8, f32, f32)) -> Option<Vec<[f32; 4]>> {
        const N: u32 = 16;
        let size = [N, N];
        let mut gpu = warp()?;
        let code = crate::host::compile(&water::source().unwrap(), s!("water_guides"), s!("cs_5_1")).unwrap();
        let pass = build(&gpu.device, &code).unwrap();
        let cells: Vec<(u8, f32, f32)> = (0..N * N).map(|i| near(i % N, i / N)).collect();
        // The normal along z in 12 and 12 bits (0x800 twice), then six bits of roughness.
        let surface: Vec<u8> = cells.iter().flat_map(|c| [0x00, 0x08, 0x80, c.0]).collect();
        let floats = |pick: fn(&(u8, f32, f32)) -> f32| cells.iter().flat_map(|c| pick(c).to_le_bytes()).collect::<Vec<u8>>();
        let surface = gpu.input(size, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &surface);
        let water_depth = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &floats(|c| c.1));
        let scene_depth = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &floats(|c| c.2));
        // There and back through a depth texture with stencil: the copy the keeping makes.
        let stencil = gpu.texture(
            size,
            DXGI_FORMAT_R32G8X24_TYPELESS,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        let kept = gpu.texture(size, DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let outs: Vec<ID3D12Resource> = (0..3)
            .map(|_| gpu.texture(size, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, unordered))
            .collect();
        let mut to_view = [[0.0f32; 4]; 4];
        (0..3).for_each(|i| to_view[i][i] = 1.0);
        let mut to_clip = [[0.0f32; 4]; 4];
        (to_clip[0][0], to_clip[1][1]) = (1.0, 1.0);
        let words = constants(size, &[to_view, to_clip]);
        // SAFETY: an open list of ours; views of our live textures in a heap of ours; buffers that
        // live through the run and are read within their own length.
        unsafe {
            let heap = gpu
                .device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: water::VIEWS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            let l = gpu.list.clone();
            let moved = |t: &ID3D12Resource, from, to| l.ResourceBarrier(&[crate::host::transition(t, from, to)]);
            moved(&water_depth, READ, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyTextureRegion(&water::whole(&stencil), 0, 0, 0, &water::whole(&water_depth), None);
            moved(&stencil, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
            l.CopyTextureRegion(&water::whole(&kept), 0, 0, 0, &water::whole(&stencil), None);
            moved(&kept, D3D12_RESOURCE_STATE_COPY_DEST, READ);
            water::write_views(
                &gpu.device,
                &heap,
                [(&surface, DXGI_FORMAT_R8G8B8A8_UNORM), (&kept, DXGI_FORMAT_R32_FLOAT), (&scene_depth, DXGI_FORMAT_R32_FLOAT)],
                [Some(&outs[0]), Some(&outs[1]), Some(&outs[2]), None],
            );
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&pass.root);
            // What the decode wrote before: 0.25 everywhere.
            let clear = gpu
                .device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 3,
                    ..Default::default()
                })
                .unwrap();
            let step = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            for (i, out) in outs.iter().enumerate() {
                let cpu = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: clear.GetCPUDescriptorHandleForHeapStart().ptr + i * step };
                let gpu_at = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: heap.GetGPUDescriptorHandleForHeapStart().ptr + ((3 + i) * step) as u64 };
                gpu.device.CreateUnorderedAccessView(out, None::<&ID3D12Resource>, Some(&uav(DXGI_FORMAT_R16G16B16A16_FLOAT)), cpu);
                l.ClearUnorderedAccessViewFloat(gpu_at, cpu, out, &[0.25; 4], &[]);
            }
            let global = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
            l.ResourceBarrier(&[global]);
            l.SetPipelineState(&pass.pso);
            l.SetComputeRoot32BitConstants(0, CONSTANTS as u32, words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
            l.Dispatch(N.div_ceil(GROUP), N.div_ceil(GROUP), 1);
            let pitch = (N as usize * 8).next_multiple_of(256);
            let mut readbacks = Vec::new();
            for out in &outs {
                let readback = gpu.buffer((pitch * N as usize) as u64, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
                moved(out, unordered, D3D12_RESOURCE_STATE_COPY_SOURCE);
                let dst = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&readback),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                                Width: N,
                                Height: N,
                                Depth: 1,
                                RowPitch: pitch as u32,
                            },
                        },
                    },
                };
                l.CopyTextureRegion(&dst, 0, 0, 0, &water::whole(out), None);
                readbacks.push(readback);
            }
            gpu.run();
            let read = |k: usize, channel: usize| -> Vec<f32> {
                let mut at = std::ptr::null_mut();
                readbacks[k].Map(0, None, Some(&mut at)).unwrap();
                let texel = |i: usize| at.cast::<u8>().add(i / N as usize * pitch + i % N as usize * 8 + channel * 2);
                let out = (0..(N * N) as usize).map(|i| half(u16::from_le_bytes([*texel(i), *texel(i).add(1)]))).collect();
                readbacks[k].Unmap(0, None);
                out
            };
            let (albedo, z, roughness, specular) = (read(0, 0), read(1, 2), read(1, 3), read(2, 0));
            Some((0..albedo.len()).map(|i| [albedo[i], z[i], roughness[i], specular[i]]).collect())
        }
    }

    #[test]
    fn on_the_software_adapter_water_is_written_where_it_stands_in_front() {
        // By rows: water in front of the ground, at the very depth the scene holds, behind it, with
        // no roughness (nothing drawn there), at no depth, and in front of the sky.
        let near = |_: u32, y: u32| match y {
            0..3 => (0x15, 0.5, 0.25),
            3..6 => (0x15, 0.5, 0.5),
            6..9 => (0x15, 0.25, 0.5),
            9..11 => (0x00, 0.5, 0.25),
            11..13 => (0x15, 0.0, 0.0),
            // (The two bits over the roughness are something else's.)
            _ => (0xD5, 0.125, 0.0),
        };
        let Some(guides) = run_water(near) else {
            eprintln!("no WARP adapter: not tested");
            return;
        };
        for (i, [albedo, z, roughness, specular]) in guides.into_iter().enumerate() {
            let y = i / 16;
            if matches!(y, 0..6 | 13..) {
                assert_eq!(albedo, 0.0, "row {y}: no colour of its own");
                assert!((z - 1.0).abs() < 2e-3, "row {y}: the water's normal, {z}");
                assert!((roughness - 21.0 / 63.0).abs() < 2e-3, "row {y}: {roughness}");
                assert!(specular > 0.01 && specular < 0.2, "row {y}: {specular}");
            } else {
                assert_eq!([albedo, z, roughness, specular], [0.25; 4], "row {y}: as the decode left it");
            }
        }
    }

    #[test]
    fn on_the_software_adapter_the_variants_hit_distance_is_the_models() {
        for (planes, inverted) in [(Some([0.1, 1000.0]), false), (Some([0.1, 1000.0]), true), (Some([0.1, 0.0]), false), (None, false)] {
            let s = scene(planes, inverted);
            let Some((got, albedo)) = run_variant(&s) else {
                eprintln!("no WARP adapter: not tested");
                return;
            };
            let mut with_distance = 0;
            for y in 0..16 {
                for x in 0..16 {
                    let want = model::hit_distance(&s, x, y);
                    let have = got[(y * 16 + x) as usize];
                    // Half precision on the way out, and the compiler's own rounding.
                    assert!(
                        (have - want).abs() <= want.abs() * 2e-3 + 2e-3,
                        "({x}, {y}) planes {planes:?} inverted {inverted}: gpu {have}, model {want}"
                    );
                    with_distance += usize::from(have != 0.0);
                }
            }
            assert!(with_distance > 150, "most pixels have a distance ({with_distance})");
            // The guides are still written: a drawn pixel's albedo as it was, the sky's neutral.
            assert!((albedo[0] - 128.0 / 255.0).abs() < 2e-3, "{}", albedo[0]);
            assert_eq!(albedo[15 * 16 + 3], 0.5);
        }
    }
}
