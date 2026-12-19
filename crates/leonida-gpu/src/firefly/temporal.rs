//! Rare over-bright samples ("spikes") of the colour the title hands DLSS,
//! bounded by the pixel's own past: `LEONIDA_UPSCALER_SPIKE_CLAMP`, off by
//! default.
//!
//! Measured on an RTX 5090 (raw captures of the colour DLSS is given): the
//! specular reflection of a wooden floor reaches the upscaler with about 11 %
//! of temporal noise and rare spikes (their median 3.5 times the pixel's
//! median). The title's own upscaler clips them; DLSS keeps them, as stars:
//! 90-97 % of the stars in its output sit on a spike of its input. The spikes
//! are not alone in their neighbourhood (the reflection is noisy all over),
//! so the spatial clamp of [`super`] misses them. Offline, over 21 frames,
//! a bound of 1.1 times the brightest of the 3x3 accumulated history around
//! the reprojected pixel took the samples above 2x the median from 13.5 to
//! 1.9 ‰, touching 8.9 % of the reflection's pixels and 0.05 % of a plain
//! wood patch, 94.6 % of the light kept. In game on an RTX 4070 Laptop, 1.25
//! took away as many stars as 1.1 (0.47 ‰ left against 0.37-0.76, 1.87-2.35
//! without the pass) and 1.5 almost none (1.71): 1.25 is the default.
//!
//! # The pass ([`record`])
//!
//! One compute pass of ours where the DLSS dispatch stands
//! (`crate::dlss` `dispatch`, after the spatial clamp when that is on). It
//! reads the colour, the depth, the motion vectors and our history of the
//! frame before, and writes a texture of ours of the colour's size and
//! format, given to DLSS in place of the colour, and the history of this
//! frame. Per pixel inside the render size:
//!
//! 1. reprojected with the motion vectors as DLSS gets them: in render pixels
//!    after the title's scale, pointing from this frame to the one before
//!    (the frame before's place is `p + v`, the convention of
//!    `crate::mvfg`'s shader, `mvfg.hlsl` lines 5-6 and `mv_of`, tuned there
//!    on this title's frames). The jitter is not taken out: whether the
//!    vectors carry it or not, the two frames' jitters differ by less than a
//!    pixel, which the 3x3 neighbourhood covers;
//! 2. no history for this pixel (none, a reset, out of the frame before, or
//!    the depth there more than [`DEPTH_TOLERANCE`] away from the pixel's,
//!    a disocclusion): the colour as it is, and the history starts again;
//! 3. else the bound is `k` times the brightest history of the 3x3 texels
//!    around the reprojected place; a pixel brighter than it is scaled down
//!    to it (hue and alpha kept), unless every one of its 8 neighbours is
//!    brighter than the bound too (the light changed there, not a spike) or
//!    it was bounded the [`RELEASE`] frames before it (a light that stays);
//! 4. the history is the bounded luminance (divided by the pre-exposure)
//!    blended with the history at the reprojected place, `alpha` its weight.
//!
//! The two guards of step 3 are not in the offline simulation: without them a
//! light that comes on (a flash, a lamp switched on, a dark history) could
//! only ever grow by 1 % a frame, or never from black.
//!
//! The history is two textures (luminance, depth, the frames bounded in a
//! row, packed in one word: [`pack`]) used in turn, made for the largest
//! render size seen and read and written as unordered views, so that a
//! pass transitions none of them; it starts again on the title's reset, a
//! change of the render size, and a gap of more than [`GAP`] between two
//! passes. The pass runs over the render size only (DLSS reads nothing of
//! the colour outside it), its views are written only for objects no table
//! of our heap shows yet ([`table`]), and its pixels bounded are counted
//! one add a group of 8x8, read back one pass in [`COPY_EVERY`]; the share
//! a minute goes to the log, with `LEONIDA_CARD_TIMES` the card's time of
//! the pass too (`crate::cardzones::tracked`).
//!
//! Off, nothing is made and nothing recorded: DLSS gets the colour as
//! before. Not part of any translation's key. Motion vectors at the output's
//! size (`FFX_DISPLAY_RESOLUTION_MV`) are not handled: the pass is then not
//! recorded (said once). A failure is said once and gives the pass up for the
//! run.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use windows::core::Interface;

use crate::host::HostList;

const SWITCH: &str = "LEONIDA_UPSCALER_SPIKE_CLAMP";
/// The ratio over the brightest history around, when the switch gives none.
pub(crate) const DEFAULT_K: f32 = 1.25;
/// The history's weight in its blend, when the switch gives none.
pub(crate) const DEFAULT_ALPHA: f32 = 0.9;
/// How far (relative, in the depth's reciprocal) the history's depth may be
/// from the pixel's and still be the same surface.
pub(crate) const DEPTH_TOLERANCE: f32 = 0.1;
/// A pixel bounded this many frames in a row passes as it is.
pub(crate) const RELEASE: u32 = 4;
/// A gap between two passes after which the history starts again.
const GAP: Duration = Duration::from_millis(250);

/// What `LEONIDA_UPSCALER_SPIKE_CLAMP` asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    pub(crate) k: f32,
    pub(crate) alpha: f32,
}

/// `LEONIDA_UPSCALER_SPIKE_CLAMP`: unset, empty or an off word: off; an on
/// word (`1` among them): on with the defaults; a number of 1 or more: on
/// with that ratio; `k,alpha` (alpha from 0 to below 1): both. Anything else
/// is read as on with the defaults, with a warning.
pub(crate) fn parse(value: Option<&str>) -> (Option<Settings>, Option<String>) {
    let Some(raw) = value else { return (None, None) };
    let said = raw.trim();
    let defaults = Settings { k: DEFAULT_K, alpha: DEFAULT_ALPHA };
    match said.to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => return (None, None),
        "1" | "on" | "true" | "yes" => return (Some(defaults), None),
        _ => {}
    }
    let mut parts = said.splitn(2, ',');
    let k = parts.next().and_then(|k| k.trim().parse::<f32>().ok());
    let alpha = match parts.next() {
        None => Some(DEFAULT_ALPHA),
        Some(a) => a.trim().parse::<f32>().ok(),
    };
    match (k, alpha) {
        (Some(k), Some(alpha)) if k.is_finite() && k >= 1.0 && (0.0..1.0).contains(&alpha) => {
            (Some(Settings { k, alpha }), None)
        }
        _ => (
            Some(defaults),
            Some(format!(
                "{said:?} is not a ratio of 1 or more (optionally `,` and a history weight from 0 to below 1); read as \
                 on with k {DEFAULT_K} and alpha {DEFAULT_ALPHA}"
            )),
        ),
    }
}

/// The switch, read once; its line said then.
pub(crate) fn settings() -> Option<Settings> {
    static READ: OnceLock<Option<Settings>> = OnceLock::new();
    *READ.get_or_init(|| {
        let (settings, warning) = parse(std::env::var(SWITCH).ok().as_deref());
        if let Some(w) = warning {
            tracing::warn!("{SWITCH}: {w}");
        }
        match settings {
            Some(s) => tracing::info!(
                k = s.k,
                alpha = s.alpha,
                "upscaler spike clamp: on; a pixel brighter than k times the brightest of its reprojected history \
                 is brought down to it before DLSS ({SWITCH})"
            ),
            None => tracing::debug!("upscaler spike clamp: off ({SWITCH})"),
        }
        settings
    })
}

/// Rec. 709 luminance, never below 0 (as the shader's `luma`).
#[cfg(test)]
fn luma(c: [f32; 3]) -> f32 {
    (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).max(0.0)
}

/// What [`bound`] did to a pixel with a history.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Kept,
    Bounded,
    /// Above the bound, but its neighbours are all above it too.
    LightChanged,
    /// Above the bound, but bounded the [`RELEASE`] frames before.
    Released,
}

/// The rule the shader runs for a pixel whose history is there: `colour`
/// (already divided by the pre-exposure), the luminance of its 8 neighbours
/// (likewise), the 3x3 history around the reprojected place, the history
/// there, the frames it was bounded in a row before. Gives the colour,
/// the history to keep, the frames bounded in a row now and what was done.
/// Written again here, for the tests.
#[cfg(test)]
pub(crate) fn bound(
    colour: [f32; 3],
    neighbours: [f32; 8],
    history_around: [f32; 9],
    history_here: f32,
    streak: u32,
    s: Settings,
) -> ([f32; 3], f32, u32, Outcome) {
    let l = luma(colour);
    let most = history_around.iter().fold(0.0f32, |m, &h| m.max(h));
    let bound = s.k * most;
    let blend = |l: f32| s.alpha * history_here + (1.0 - s.alpha) * l;
    if l <= bound {
        return (colour, blend(l), 0, Outcome::Kept);
    }
    if neighbours.iter().all(|&n| n > bound) {
        return (colour, blend(l), 0, Outcome::LightChanged);
    }
    if streak >= RELEASE {
        return (colour, blend(l), 0, Outcome::Released);
    }
    let f = bound / l;
    ([colour[0] * f, colour[1] * f, colour[2] * f], blend(bound), streak + 1, Outcome::Bounded)
}

/// Whether the history's depth `before` is the pixel's `now`, both as
/// reciprocal depths (1 near, 0 far).
#[cfg(test)]
pub(crate) fn same_surface(now: f32, before: f32) -> bool {
    (now - before).abs() <= DEPTH_TOLERANCE * now.max(before)
}

/// The history's texel of a pixel, one 32-bit word ([`HISTORY`]): the
/// luminance's half float without its sign (it is never below 0) in bits
/// 0-14, the reciprocal depth's half float, held in 0-1 so that its sign and
/// top exponent bit are 0, in bits 16-29, and the frames bounded in a row
/// (0 to [`RELEASE`]) in bit 15 (its lowest bit) and bits 30-31. The same
/// half floats as the four-half texel it replaces, in half the bytes.
#[cfg(test)]
pub(crate) fn pack(luma_half: u16, depth_half: u16, streak: u32) -> u32 {
    u32::from(luma_half & 0x7fff) | (u32::from(depth_half & 0x3fff) << 16) | ((streak & 1) << 15) | ((streak >> 1) << 30)
}

/// [`pack`] read back: the luminance's and the depth's half floats, the
/// frames bounded in a row.
#[cfg(test)]
pub(crate) fn unpack(texel: u32) -> (u16, u16, u32) {
    ((texel & 0x7fff) as u16, ((texel >> 16) & 0x3fff) as u16, ((texel >> 15) & 1) | ((texel >> 30) << 1))
}

/// The pass, mirroring [`bound`], [`same_surface`] and [`pack`]. `t0` the
/// colour, `t1` its depth, `t2` the motion vectors; `u0` ours, `u1` the
/// history before, `u2` the history after (both histories rest as unordered
/// views), `u3` the count of pixels bounded. Run over the render size only:
/// DLSS reads no texel of the colour outside it.
pub(crate) const SHADER: &str = r"
cbuffer Constants : register(b0) {
    uint2 render;
    float2 vscale;
    float k;
    float alpha;
    float inv_pre;
    float depth_tol;
    uint flags;
    uint release;
};
#define F_VALID 1u
#define F_DEPTH_INVERTED 2u
Texture2D<float4> colour : register(t0);
Texture2D<float4> depth : register(t1);
Texture2D<float4> vectors : register(t2);
RWTexture2D<float4> bounded : register(u0);
RWTexture2D<uint> before : register(u1);
RWTexture2D<uint> after : register(u2);
RWByteAddressBuffer changed : register(u3);

groupshared uint group_changed;

bool finite4(float4 v) {
    uint4 e = asuint(v) & 0x7f800000u;
    return all(e != 0x7f800000u);
}

float luma(float4 c) {
    return max(dot(c.rgb, float3(0.2126, 0.7152, 0.0722)), 0.0);
}

float history_luma(uint h) {
    return f16tof32(h & 0x7fffu);
}

float history_depth(uint h) {
    return f16tof32((h >> 16) & 0x3fffu);
}

uint history_streak(uint h) {
    return ((h >> 15) & 1u) | ((h >> 30) << 1);
}

uint history_pack(float l, float rz, uint streak) {
    return (f32tof16(l) & 0x7fffu) | ((f32tof16(rz) & 0x3fffu) << 16) | ((streak & 1u) << 15) | ((streak >> 1) << 30);
}

// The pixel at `p` (inside the render size): its colour bounded into ours,
// its history after; whether it was bounded.
bool spike(int2 p) {
    float4 c = colour.Load(int3(p, 0));
    int2 last = int2(render) - 1;
    float d = depth.Load(int3(p, 0)).x;
    float rz = (flags & F_DEPTH_INVERTED) != 0u ? d : 1.0 - d;
    // Held in 0-1, where a depth is: the packing's room.
    rz = min(max(rz, 0.0), 1.0);
    bool sound = finite4(c);
    float l = sound ? luma(c) * inv_pre : 0.0;
    float4 o = c;
    bool change = false;
    bool has_history = false;
    float here = 0.0;
    uint streak = 0u;
    if ((flags & F_VALID) != 0u && sound) {
        float2 m = vectors.Load(int3(p, 0)).xy * vscale;
        float2 at = float2(p) + 0.5 + m;
        if (all(m == m) && all(at >= 0.0) && all(at < float2(render))) {
            int2 q = int2(floor(at));
            uint h = before[q];
            float hz = history_depth(h);
            if (abs(rz - hz) <= depth_tol * max(rz, hz)) {
                has_history = true;
                here = history_luma(h);
                float most = 0.0;
                [unroll] for (int dy = -1; dy <= 1; dy++) {
                    [unroll] for (int dx = -1; dx <= 1; dx++) {
                        int2 r = clamp(q + int2(dx, dy), int2(0, 0), last);
                        most = max(most, history_luma(before[r]));
                    }
                }
                float bound = k * most;
                if (l > bound) {
                    bool all_above = true;
                    [unroll] for (int ny = -1; ny <= 1; ny++) {
                        [unroll] for (int nx = -1; nx <= 1; nx++) {
                            if (nx == 0 && ny == 0) {
                                continue;
                            }
                            int2 r = clamp(p + int2(nx, ny), int2(0, 0), last);
                            float4 n = colour.Load(int3(r, 0));
                            float nl = finite4(n) ? luma(n) * inv_pre : 0.0;
                            all_above = all_above && nl > bound;
                        }
                    }
                    uint was = history_streak(h);
                    if (!all_above && was < release) {
                        o = float4(c.rgb * (bound / l), c.a);
                        l = bound;
                        change = true;
                        streak = was + 1u;
                    }
                }
            }
        }
    }
    bounded[p] = o;
    float kept = has_history ? alpha * here + (1.0 - alpha) * l : l;
    // Held inside half floats: an infinite history would never bound again.
    after[p] = history_pack(min(kept, 65000.0), rz, streak);
    return change;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint gi : SV_GroupIndex) {
    if (gi == 0u) {
        group_changed = 0u;
    }
    GroupMemoryBarrierWithGroupSync();
    if (all(id.xy < render) && spike(int2(id.xy))) {
        InterlockedAdd(group_changed, 1u);
    }
    GroupMemoryBarrierWithGroupSync();
    // One add a group, not one a pixel bounded.
    if (gi == 0u && group_changed != 0u) {
        changed.InterlockedAdd(0, group_changed);
    }
}
";

/// The constants' 32-bit values.
const CONSTANTS: u32 = 10;
const F_VALID: u32 = 1;
const F_DEPTH_INVERTED: u32 = 2;
/// Views a pass's table holds: 3 shader views, 3 unordered access views.
const TABLE: u32 = 6;
/// Tables in our heap. A table is written again only for objects it does
/// not show already, and then the one used longest ago: it was last used
/// [`TABLES`] passes before at least, as long as a ring of that many.
const TABLES: u32 = 16;
/// The history's format ([`pack`]): luminance, reciprocal depth, frames
/// bounded in a row in one word.
const HISTORY: DXGI_FORMAT = DXGI_FORMAT_R32_UINT;
/// The state the history rests in: both are read and written as unordered
/// views, so they are never transitioned.
const HISTORY_REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
/// The count of pixels bounded is copied for the CPU one pass in this many
/// (it only goes to the log once a minute).
const COPY_EVERY: u64 = 64;
/// The name of the pass's card time (`crate::cardzones`): one string, so
/// that its address is one.
static ZONE: &str = "layer: upscaler spike clamp";

const _: () = assert!(RELEASE <= 7, "the history packs the frames bounded in a row in 3 bits");

static GIVEN_UP: OnceLock<String> = OnceLock::new();
static PASSES: AtomicU64 = AtomicU64::new(0);
static PIXELS: AtomicU64 = AtomicU64::new(0);
static REPORTED: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
const REPORT_EVERY: Duration = Duration::from_secs(60);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("upscaler spike clamp: given up for the run; DLSS gets the colour as it was: {why}");
    }
}

/// What the dispatch gives the pass.
pub(crate) struct Inputs<'a> {
    /// The colour DLSS would be given (the title's host texture, or the
    /// spatial clamp's), readable by shaders.
    pub(crate) colour: &'a ID3D12Resource,
    pub(crate) depth: &'a ID3D12Resource,
    pub(crate) vectors: &'a ID3D12Resource,
    pub(crate) render: [u32; 2],
    /// The vectors' scale to render pixels, as DLSS gets it.
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) vectors_at_output: bool,
    pub(crate) depth_inverted: bool,
    /// The title's reset.
    pub(crate) reset: bool,
    /// The pre-exposure DLSS gets (finite, above 0).
    pub(crate) pre_exposure: f32,
}

/// A table of our heap: the objects its views show, in its order (held, so
/// that no other object takes one's address while the views stand), and
/// the pass that last used it.
#[derive(Default)]
struct Table {
    shows: Option<[ID3D12Resource; TABLE as usize]>,
    used: u64,
}

/// The history between passes.
struct Kept {
    texture: Option<ID3D12Resource>,
    history: Option<[ID3D12Resource; 2]>,
    /// The size the history was made of: the largest render size seen.
    made: [u32; 2],
    /// The render size the history holds.
    render: [u32; 2],
    /// The history the next pass reads.
    current: usize,
    valid: bool,
    last: Option<Instant>,
    tables: Vec<Table>,
    /// Passes recorded.
    passes: u64,
}

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    count: ID3D12Resource,
    read_back: ID3D12Resource,
    seen: *const u32,
    kept: Mutex<Kept>,
}

// SAFETY: D3D12 objects are free-threaded; `seen` points into a mapping
// kept for the process, read only.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| Pass::new(device).map_err(|e| give_up(format!("its objects ({e})"))).ok()).as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        use windows::core::s;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // t0-t2, then u0-u2.
        let ranges = [
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                NumDescriptors: 3,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 0,
            },
            D3D12_DESCRIPTOR_RANGE {
                RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
                NumDescriptors: 3,
                BaseShaderRegister: 0,
                RegisterSpace: 0,
                OffsetInDescriptorsFromTableStart: 3,
            },
        ];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: ranges.len() as u32,
                        pDescriptorRanges: ranges.as_ptr(),
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            // u3: the count, a root view.
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 3, RegisterSpace: 0 },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 0,
            pStaticSamplers: std::ptr::null(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let code = crate::host::compile(SHADER, s!("main"), s!("cs_5_1"))?;
        let count = super::buffer(
            device,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COMMON,
        )?;
        let read_back =
            super::buffer(device, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST)?;
        // SAFETY: as `super::Pass::new`: the description points at the live
        // parameters and ranges; the blob's bytes are used before it is
        // dropped; plain creations; the read-back mapping, kept for the run.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pipeline: ID3D12PipelineState = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: TABLES * TABLE,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            let mut mapped: *mut c_void = std::ptr::null_mut();
            read_back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 4 }), Some(&mut mapped))?;
            if mapped.is_null() {
                return Err(windows::core::Error::empty());
            }
            crate::cardzones::track(ZONE);
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                root,
                pipeline,
                count,
                read_back,
                seen: mapped.cast::<u32>().cast_const(),
                kept: Mutex::new(Kept {
                    texture: None,
                    history: None,
                    made: [0, 0],
                    render: [0, 0],
                    current: 0,
                    valid: false,
                    last: None,
                    tables: (0..TABLES).map(|_| Table::default()).collect(),
                    passes: 0,
                }),
            })
        }
    }

    fn seen(&self) -> u32 {
        // SAFETY: the mapping of 4 aligned bytes kept for the run.
        unsafe { self.seen.read_volatile() }
    }
}

/// The table to use for views of `shows`, and whether its views must be
/// written: the table that shows them already, else the one used longest
/// ago (now showing them). Tables unused for [`TABLES`] passes let go of
/// what they hold.
fn table(tables: &mut [Table], shows: &[ID3D12Resource; TABLE as usize], pass: u64) -> (usize, bool) {
    let same = |t: &Table| t.shows.as_ref().is_some_and(|s| s.iter().zip(shows).all(|(a, b)| a.as_raw() == b.as_raw()));
    let (at, fresh) = match tables.iter().position(same) {
        Some(at) => (at, false),
        None => (tables.iter().enumerate().min_by_key(|(_, t)| t.used).map_or(0, |(at, _)| at), true),
    };
    if fresh {
        tables[at].shows = Some(shows.clone());
    }
    tables[at].used = pass;
    for t in tables.iter_mut() {
        if t.used + u64::from(TABLES) <= pass {
            t.shows = None;
        }
    }
    (at, fresh)
}

/// A committed texture of ours, resting in `rest`.
fn texture(
    device: &ID3D12Device,
    desc: &D3D12_RESOURCE_DESC,
    rest: D3D12_RESOURCE_STATES,
    what: &str,
) -> Option<ID3D12Resource> {
    let made_desc = D3D12_RESOURCE_DESC {
        MipLevels: 1,
        Alignment: 0,
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..*desc
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    let result = unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &made_desc, rest, None, &mut made) };
    match (result, made) {
        (Ok(()), Some(t)) => {
            crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &t);
            crate::residency::set_resource(device, &t, crate::residency::Priority::Critical);
            Some(t)
        }
        (result, _) => {
            give_up(format!("{what} ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
            None
        }
    }
}

/// Where the switch is on: the pass recorded into `list`, and our texture to
/// give DLSS in place of the colour (in the non-pixel and pixel
/// shader-resource state; written inside the render size only). None (the
/// colour as it is) where it is off, given up or not handled for this
/// dispatch.
pub(crate) fn record(list: &HostList, state: &mut crate::draw::State, inputs: &Inputs) -> Option<ID3D12Resource> {
    let settings = settings()?;
    if GIVEN_UP.get().is_some() {
        return None;
    }
    if inputs.vectors_at_output {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                "upscaler spike clamp: the motion vectors are at the output's size, which the pass does not handle; \
                 DLSS gets the colour as it was (said once)"
            );
        }
        return None;
    }
    let host = crate::host::host()?;
    let device = &host.device;
    let pass = pass(device)?;
    // SAFETY: live resources.
    let (desc, depth_desc, vectors_desc) =
        unsafe { (inputs.colour.GetDesc(), inputs.depth.GetDesc(), inputs.vectors.GetDesc()) };
    let (width, height) = (desc.Width as u32, desc.Height);
    let render = [inputs.render[0].min(width), inputs.render[1].min(height)];
    let plain = |d: &D3D12_RESOURCE_DESC| {
        d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D && d.DepthOrArraySize == 1 && d.SampleDesc.Count == 1
    };
    if !plain(&desc) || !plain(&depth_desc) || !plain(&vectors_desc) {
        give_up(format!("the colour, depth or motion vectors are no plain 2D texture ({desc:?})"));
        return None;
    }
    let covers = |d: &D3D12_RESOURCE_DESC| d.Width >= u64::from(render[0]) && d.Height >= render[1];
    if render.contains(&0) || !covers(&depth_desc) || !covers(&vectors_desc) {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                render = format_args!("{}x{}", render[0], render[1]),
                "upscaler spike clamp: the depth or motion vectors are smaller than the render size; DLSS gets the \
                 colour as it was for such a dispatch (said once)"
            );
        }
        return None;
    }
    let mut kept = pass.kept.lock().unwrap_or_else(|e| e.into_inner());
    // Our texture, of the colour's size and format.
    let fits = kept.texture.as_ref().is_some_and(|t| {
        // SAFETY: a live resource.
        let d = unsafe { t.GetDesc() };
        (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format)
    });
    if !fits {
        if !super::usable(device, desc.Format) {
            give_up(format!("the colour's format {} cannot be read and stored by shaders on this host", desc.Format.0));
            return None;
        }
        kept.texture = Some(texture(device, &desc, super::REST, "its texture")?);
        tracing::info!(
            size = format_args!("{width}x{height}"),
            format = desc.Format.0,
            "upscaler spike clamp: a texture made for the colour's size and format"
        );
    }
    // The history, made for the largest render size seen (a smaller one
    // uses its corner), so that a render size that moves makes nothing.
    if kept.history.is_none() || render[0] > kept.made[0] || render[1] > kept.made[1] {
        let made = [render[0].max(kept.made[0]), render[1].max(kept.made[1])];
        let history_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(made[0]),
            Height: made[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: HISTORY,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        // The old pair goes first: both are never held at once.
        kept.history = None;
        let a = texture(device, &history_desc, HISTORY_REST, "its history")?;
        let b = texture(device, &history_desc, HISTORY_REST, "its history")?;
        kept.history = Some([a, b]);
        kept.made = made;
        kept.valid = false;
        tracing::info!(
            size = format_args!("{}x{}", made[0], made[1]),
            "upscaler spike clamp: its history made for the largest render size seen"
        );
    }
    if kept.render != render {
        // Another render size: the history starts again, as when it was made
        // for each size.
        kept.render = render;
        kept.valid = false;
    }
    let now = Instant::now();
    let valid = kept.valid && !inputs.reset && kept.last.is_some_and(|t| now.saturating_duration_since(t) <= GAP);
    let (Some(ours), Some(history)) = (kept.texture.clone(), kept.history.clone()) else { return None };
    let [read, write] = if kept.current == 0 { history } else { [history[1].clone(), history[0].clone()] };
    kept.current = 1 - kept.current;
    kept.valid = true;
    kept.last = Some(now);
    let shows = [
        inputs.colour.clone(),
        inputs.depth.clone(),
        inputs.vectors.clone(),
        ours.clone(),
        read.clone(),
        write.clone(),
    ];
    kept.passes += 1;
    let passes = kept.passes;
    let (at, fresh) = table(&mut kept.tables, &shows, passes);
    drop(kept);

    let scale = inputs.vectors_scale.map(|s| if s == 0.0 { 1.0 } else { s });
    let flags = if valid { F_VALID } else { 0 } | if inputs.depth_inverted { F_DEPTH_INVERTED } else { 0 };
    let constants: [u32; CONSTANTS as usize] = [
        render[0],
        render[1],
        scale[0].to_bits(),
        scale[1].to_bits(),
        settings.k.to_bits(),
        settings.alpha.to_bits(),
        (1.0 / inputs.pre_exposure).to_bits(),
        DEPTH_TOLERANCE.to_bits(),
        flags,
        RELEASE,
    ];
    let slot = at as u32 * TABLE;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
    let srv = |format: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let uav = |format: DXGI_FORMAT| D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    use crate::host::transition;
    crate::cardzones::own(list, ZONE);
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "upscaler spike clamp (ours): the colour's spikes bounded by its history into our texture".to_owned());
    let l = &list.list;
    let read_format = crate::mvfg::read_format;
    let copy = passes % COPY_EVERY == 1;
    // SAFETY: an open list; a table of our heap that no list in flight
    // uses unless it shows the same objects ([`table`]); the title's colour,
    // depth and vectors, live through the dispatch and readable; our
    // textures, which the list keeps; our heap, root signature, pipeline and
    // buffers, live as long as the process; constants of the root
    // signature's count. The count buffer as in `super::record`.
    unsafe {
        if fresh {
            device.CreateShaderResourceView(inputs.colour, Some(&srv(desc.Format)), cpu(0));
            crate::shows::wrote(cpu(0), Some(inputs.colour), "as the spike clamp's view of the upscaler's colour");
            device.CreateShaderResourceView(inputs.depth, Some(&srv(read_format(depth_desc.Format))), cpu(1));
            crate::shows::wrote(cpu(1), Some(inputs.depth), "as the spike clamp's view of the upscaler's depth");
            device.CreateShaderResourceView(inputs.vectors, Some(&srv(read_format(vectors_desc.Format))), cpu(2));
            crate::shows::wrote(cpu(2), Some(inputs.vectors), "as the spike clamp's view of the motion vectors");
            device.CreateUnorderedAccessView(&ours, None::<&ID3D12Resource>, Some(&uav(desc.Format)), cpu(3));
            crate::shows::wrote(cpu(3), Some(&ours), "as the spike clamp's view of its texture");
            device.CreateUnorderedAccessView(&read, None::<&ID3D12Resource>, Some(&uav(HISTORY)), cpu(4));
            crate::shows::wrote(cpu(4), Some(&read), "as the spike clamp's view of its history");
            device.CreateUnorderedAccessView(&write, None::<&ID3D12Resource>, Some(&uav(HISTORY)), cpu(5));
            crate::shows::wrote(cpu(5), Some(&write), "as the spike clamp's view of its next history");
        }
        l.settle();
        l.ResourceBarrier(&[
            transition(&ours, super::REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
            // The histories' writes and reads of the pass before, done.
            D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() },
        ]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        l.SetComputeRootUnorderedAccessView(2, pass.count.GetGPUVirtualAddress());
        l.Dispatch(render[0].div_ceil(super::GROUP), render[1].div_ceil(super::GROUP), 1);
        if copy {
            l.ResourceBarrier(&[
                transition(&ours, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, super::REST),
                transition(&pass.count, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE),
            ]);
            l.CopyBufferRegion(&pass.read_back, 0, &pass.count, 0, 4);
            l.ResourceBarrier(&[transition(
                &pass.count,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )]);
        } else {
            l.ResourceBarrier(&[transition(&ours, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, super::REST)]);
        }
    }
    list.keep(&ours);
    list.keep(&read);
    list.keep(&write);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
    PIXELS.fetch_add(u64::from(render[0]) * u64::from(render[1]), Relaxed);
    report(pass.seen());
    Some(ours)
}

/// The share of pixels bounded, at INFO, once a minute at most (the count
/// read back one pass in [`COPY_EVERY`], so up to that many passes late),
/// and with `LEONIDA_CARD_TIMES` the card's time of the pass in another line.
fn report(seen: u32) {
    let now = Instant::now();
    let mut last = REPORTED.lock().unwrap_or_else(|e| e.into_inner());
    let Some((at, before)) = *last else {
        *last = Some((now, seen));
        PIXELS.store(0, Relaxed);
        PASSES.store(0, Relaxed);
        crate::cardzones::tracked(ZONE);
        return;
    };
    let elapsed = now.saturating_duration_since(at);
    if elapsed < REPORT_EVERY {
        return;
    }
    *last = Some((now, seen));
    drop(last);
    let passes = PASSES.swap(0, Relaxed);
    let pixels = PIXELS.swap(0, Relaxed);
    let bounded = seen.wrapping_sub(before);
    tracing::info!(
        bounded,
        pixels,
        passes,
        per_mille = format_args!("{:.3}", per_mille(bounded, pixels)),
        seconds = elapsed.as_secs(),
        "upscaler spike clamp: pixels bounded by their history since the last report, of the pixels seen ({SWITCH})"
    );
    match crate::cardzones::tracked(ZONE) {
        Some(card) if card.stretches > 0 => tracing::info!(
            ms_per_pass = format_args!("{:.3}", card.ms / card.stretches as f64),
            longest_ms = format_args!("{:.3}", card.longest_ms),
            passes = card.stretches,
            seconds = elapsed.as_secs(),
            "upscaler spike clamp: the card's time of the pass since the last report (LEONIDA_CARD_TIMES)"
        ),
        Some(_) => tracing::info!("upscaler spike clamp: no time of the pass landed since the last report (LEONIDA_CARD_TIMES)"),
        None => {}
    }
}

/// `part` of `whole` in thousandths (0 for nothing seen).
fn per_mille(part: u32, whole: u64) -> f64 {
    if whole == 0 { 0.0 } else { f64::from(part) * 1000.0 / whole as f64 }
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_ALPHA, DEFAULT_K, Outcome, RELEASE, SHADER, Settings, bound, luma, pack, parse, per_mille, same_surface,
        unpack,
    };

    const D: Settings = Settings { k: DEFAULT_K, alpha: DEFAULT_ALPHA };

    #[test]
    fn the_switch_reads_off_on_a_ratio_and_a_weight() {
        for off in [None, Some(""), Some("0"), Some(" off "), Some("no")] {
            assert_eq!(parse(off), (None, None), "{off:?}");
        }
        for on in ["1", "on", "TRUE", "yes "] {
            assert_eq!(parse(Some(on)), (Some(D), None), "{on}");
        }
        assert_eq!(parse(Some("1.25")), (Some(Settings { k: 1.25, alpha: DEFAULT_ALPHA }), None));
        assert_eq!(parse(Some("1.0")), (Some(Settings { k: 1.0, alpha: DEFAULT_ALPHA }), None));
        assert_eq!(parse(Some("1.5, 0.8")), (Some(Settings { k: 1.5, alpha: 0.8 }), None));
        assert_eq!(parse(Some("1.1,0")), (Some(Settings { k: 1.1, alpha: 0.0 }), None));
        for bad in ["0.9", "nope", "inf", "NaN", "1.1,1", "1.1,-0.1", "1.1,x", "1.1,0.9,3"] {
            let (s, warning) = parse(Some(bad));
            assert_eq!(s, Some(D), "{bad}");
            assert!(warning.is_some(), "{bad}");
        }
    }

    #[test]
    fn a_spike_over_its_history_is_brought_to_k_times_the_brightest_history_keeping_its_hue() {
        let history = [1.0, 0.9, 1.0, 1.1, 1.0, 0.8, 1.0, 1.0, 0.95];
        // Neighbours around the bound and below: a spike among noise.
        let neighbours = [1.0, 1.3, 0.9, 1.0, 1.2, 1.0, 0.8, 1.1];
        let colour = [8.0, 4.0, 2.0];
        let (out, kept, streak, what) = bound(colour, neighbours, history, 1.0, 0, D);
        assert_eq!(what, Outcome::Bounded);
        let b = DEFAULT_K * 1.1;
        assert!((luma(out) - b).abs() < 1e-4, "{}", luma(out));
        assert!((out[0] / out[1] - 2.0).abs() < 1e-5 && (out[1] / out[2] - 2.0).abs() < 1e-5);
        // The history takes the bounded light, not the spike.
        assert!((kept - (0.9 * 1.0 + 0.1 * b)).abs() < 1e-5);
        assert_eq!(streak, 1);
    }

    #[test]
    fn light_at_or_under_the_bound_passes_as_it_is() {
        let history = [1.0; 9];
        let at = [1.0; 3];
        let (out, kept, streak, what) = bound(at, [0.0; 8], history, 1.0, 3, D);
        assert_eq!((out, streak, what), (at, 0, Outcome::Kept));
        assert!((kept - (0.9 + 0.1 * luma(at))).abs() < 1e-5);
        let dim = [0.2, 0.2, 0.2];
        assert_eq!(bound(dim, [0.0; 8], history, 1.0, 0, D).3, Outcome::Kept);
    }

    #[test]
    fn light_that_comes_on_around_the_pixel_is_not_a_spike() {
        // A flash: every neighbour above the bound too.
        let (out, kept, _, what) = bound([5.0; 3], [4.0; 8], [1.0; 9], 1.0, 0, D);
        assert_eq!((out, what), ([5.0; 3], Outcome::LightChanged));
        assert!((kept - (0.9 + 0.1 * 5.0)).abs() < 1e-5);
        // From a black history: not held at black.
        assert_eq!(bound([0.5; 3], [0.4; 8], [0.0; 9], 0.0, 0, D).3, Outcome::LightChanged);
        // One neighbour under the bound: bounded.
        let mut n = [4.0; 8];
        n[7] = 1.0;
        assert_eq!(bound([5.0; 3], n, [1.0; 9], 1.0, 0, D).3, Outcome::Bounded);
    }

    #[test]
    fn a_light_that_stays_is_released_after_the_frames_bounded_in_a_row() {
        let mut streak = 0;
        let mut history = 0.0f32;
        let mut released = None;
        for frame in 0..20 {
            let (_, kept, s, what) = bound([3.0; 3], [0.0; 8], [history; 9], history, streak, D);
            if what == Outcome::Released {
                released = Some(frame);
                break;
            }
            assert_eq!(what, Outcome::Bounded);
            (history, streak) = (kept, s);
        }
        assert_eq!(released, Some(RELEASE as usize));
    }

    #[test]
    fn the_depth_must_be_within_the_tolerance_for_the_history_to_count() {
        assert!(same_surface(0.5, 0.5));
        assert!(same_surface(0.5, 0.46));
        assert!(!same_surface(0.5, 0.4));
        assert!(!same_surface(0.01, 0.5));
        // The sky (both at the far plane) is the same surface.
        assert!(same_surface(0.0, 0.0));
    }

    #[test]
    fn the_history_packs_its_half_floats_and_the_frames_bounded_in_one_word() {
        // Half floats: 0, 1, the largest history kept (65000 rounds to
        // 64992), a small luminance, the depth's 0, 1 and between.
        let lumas = [0x0000u16, 0x3c00, 0x7bef, 0x0001, 0x1234];
        let depths = [0x0000u16, 0x3c00, 0x3800, 0x0001, 0x2abc];
        for &l in &lumas {
            for &d in &depths {
                for streak in 0..=RELEASE {
                    assert_eq!(unpack(pack(l, d, streak)), (l, d, streak), "{l:#x} {d:#x} {streak}");
                }
            }
        }
        // A luminance of -0 and a depth of -0 read as 0, not as frames bounded.
        assert_eq!(unpack(pack(0x8000, 0x8000, 0)), (0, 0, 0));
        // Every frame count up to the release, with the largest halves, stays apart.
        let words: Vec<u32> = (0..=RELEASE).map(|s| pack(0x7bef, 0x3c00, s)).collect();
        for (i, a) in words.iter().enumerate() {
            assert!(words[i + 1..].iter().all(|b| b != a));
        }
    }

    #[test]
    fn the_share_is_counted_in_thousandths() {
        assert_eq!(per_mille(0, 0), 0.0);
        assert!((per_mille(5, 10_000) - 0.5).abs() < 1e-12);
    }

    #[cfg(windows)]
    #[test]
    fn the_shader_compiles() {
        crate::host::compile(SHADER, windows::core::s!("main"), windows::core::s!("cs_5_1")).expect("the spike shader");
    }
}
