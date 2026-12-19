//! Lone over-bright pixels ("fireflies") taken out of the colour the
//! title hands its upscaler, before ours (DLSS Super Resolution or Ray
//! Reconstruction, FSR, DittoSR) gets it: `LEONIDA_UPSCALER_FIREFLY_CLAMP`,
//! off by default.
//!
//! Measured on an RTX 5090: the reflections' ray-traced light leaves a few
//! pixels far brighter than everything around them (about 0.4 a frame at
//! 3840x2160). The title's own upscaler smothers them (0 a frame with
//! `LEONIDA_UPSCALER=off`); DLSS (about 0.45 a frame) and FSR 3.1 (about
//! 0.2) keep them in their history, as stars. So, as the title does, the
//! outliers are clamped before the upscaler sees them.
//!
//! # The pass ([`record`])
//!
//! One compute pass of ours where the dispatch stands, in the title's list
//! (`crate::dlss` `dispatch` and `crate::fsr` `dispatch`, after the
//! title's colour has its host copy and is readable). It reads the colour
//! and writes a texture of ours of its size and format, which the upscaler
//! is then given in place of the colour: the title's texture is never
//! written (it may have no unordered access, and a pass writing what its
//! neighbours read would race). Inside the render size each pixel is
//! compared with the 8 around it ([`clamp`]); outside it, copied as is.
//! Our texture rests in the shader-resource state (as the upscalers read
//! their inputs), and goes to unordered access for the pass and back.
//!
//! Pixels clamped are counted on the card by an atomic add into a buffer
//! of ours (rare: only clamped pixels add); the buffer is copied after each
//! pass into a read-back buffer, mapped for the run, whose value the CPU
//! reads whenever it likes, a frame or two late, without waiting for the
//! card: the count a minute goes to the log at INFO (one count for each
//! rule).
//!
//! # The box clamp (`LEONIDA_UPSCALER_BOX_CLAMP`)
//!
//! A second rule in the same pass, off by default and combinable with the
//! first. Measured on an RTX 5090 (a parquet's specular reflection, pixels
//! more than 20 levels above their median over 200 frames): the title's
//! upscaler 0.38 per thousand, DLSS Super Resolution 2.4 to 5, FSR 4.1 to
//! 4.6; the reflection "boils" in patches of 10 to 30 pixels for a few
//! hundred milliseconds, which the 8-neighbour rule above, made for lone
//! pixels, cannot see. The title's upscaler clamps its history to the 3x3
//! neighbourhood's minimum and maximum; ours get the raw colour. Without a
//! history to clamp, this rule clamps the colour itself ([`box_clamp`]):
//! a pixel's luminance is limited to the highest luminance of the ring of
//! pixels at Chebyshev distance `radius` around it (the 8r pixels on the
//! border of its (2r+1)-wide box), widened by `k` times that ring's range
//! (highest minus lowest), and scaled down to it, its hue and alpha kept.
//!
//! The compromise. At radius 1 the ring is the 3x3 box without the
//! pixel itself. Wider, the inside of the box is left out on purpose: a
//! patch is its own neighbour, so a full 5x5 box around a pixel of a 4x3
//! patch holds the patch's own brightness and clamps nothing (a test shows
//! it). With the ring only, a bright spot no wider and no taller than
//! `radius` is seen against what lies around it and brought down to it,
//! while a highlight that goes on past the ring (an edge, a line, a lit
//! surface) finds itself in the ring and is kept: a pixel at a bright edge
//! or on a one-pixel bright line is never touched. What cannot be told
//! apart without a history: a small light that is really there and as
//! small (a far lamp, a headlight a few pixels across, a sparkle) is
//! brought down just as a boiling patch is, every frame, so it looks dimmer
//! (the title's upscaler keeps it through its history). Only the top is
//! clamped: raising a small dark spot (text, wires, a window) would fill
//! fine dark detail in, and the measured fault is the bright one. `k`
//! (default 0.25) widens the bound on rings that already vary, so a noisy
//! surround leaves its pixels be; a larger `radius` catches larger patches
//! and more of the small lights.
//!
//! Off, nothing is made and nothing recorded: the upscaler gets the
//! title's colour as before. Not part of any translation's key: no
//! shader is prepared again. A failure (the compiler, the host's objects, a
//! format the host cannot read and store) is said once and gives the pass
//! up for the run: the upscaler gets the title's colour.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;

/// The ratio over the brightest neighbour above which a pixel is clamped,
/// when the switch gives none.
pub(crate) const DEFAULT_K: f32 = 4.0;
/// The luminance at or below which no pixel is clamped (the dark parts of
/// the picture keep their noise), when the switch gives none.
pub(crate) const DEFAULT_FLOOR: f32 = 1.0;

/// What `LEONIDA_UPSCALER_FIREFLY_CLAMP` asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    pub(crate) k: f32,
    pub(crate) floor: f32,
}

/// `LEONIDA_UPSCALER_FIREFLY_CLAMP`: unset, empty or an off word: off; an
/// on word (`1` among them): on with the defaults; a number above 1: on
/// with that ratio; `k,floor`: both. Anything else is read as on with the
/// defaults, with a warning.
pub(crate) fn parse(value: Option<&str>) -> (Option<Settings>, Option<String>) {
    let Some(raw) = value else { return (None, None) };
    let said = raw.trim();
    let defaults = Settings { k: DEFAULT_K, floor: DEFAULT_FLOOR };
    match said.to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => return (None, None),
        "1" | "on" | "true" | "yes" => return (Some(defaults), None),
        _ => {}
    }
    let mut parts = said.splitn(2, ',');
    let k = parts.next().and_then(|k| k.trim().parse::<f32>().ok());
    let floor = match parts.next() {
        None => Some(DEFAULT_FLOOR),
        Some(f) => f.trim().parse::<f32>().ok(),
    };
    match (k, floor) {
        (Some(k), Some(floor)) if k.is_finite() && k > 1.0 && floor.is_finite() && floor >= 0.0 => {
            (Some(Settings { k, floor }), None)
        }
        _ => (
            Some(defaults),
            Some(format!(
                "{said:?} is not a ratio above 1 (optionally `,` and a floor of 0 or more); read as on with k {DEFAULT_K}"
            )),
        ),
    }
}

/// The switch, read once; its line said then.
pub(crate) fn settings() -> Option<Settings> {
    static READ: OnceLock<Option<Settings>> = OnceLock::new();
    *READ.get_or_init(|| {
        let (settings, warning) = parse(std::env::var("LEONIDA_UPSCALER_FIREFLY_CLAMP").ok().as_deref());
        if let Some(w) = warning {
            tracing::warn!("LEONIDA_UPSCALER_FIREFLY_CLAMP: {w}");
        }
        match settings {
            Some(s) => tracing::info!(
                k = s.k,
                floor = s.floor,
                "upscaler firefly clamp: on; a pixel brighter than k times its brightest neighbour (and above the \
                 floor) is brought down to it before the upscaler (LEONIDA_UPSCALER_FIREFLY_CLAMP)"
            ),
            None => tracing::debug!("upscaler firefly clamp: off (LEONIDA_UPSCALER_FIREFLY_CLAMP)"),
        }
        settings
    })
}

/// The ring's distance when `LEONIDA_UPSCALER_BOX_CLAMP` is only switched
/// on (`on`, `yes`, `true`): the 5x5 box's border.
pub(crate) const DEFAULT_RADIUS: u32 = 2;
/// The widest ring the switch takes (8r samples a pixel).
pub(crate) const MAX_RADIUS: u32 = 8;
/// How much of the ring's range widens its highest luminance, when the
/// switch gives none.
pub(crate) const DEFAULT_BOX_K: f32 = 0.25;

/// What `LEONIDA_UPSCALER_BOX_CLAMP` asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BoxSettings {
    pub(crate) radius: u32,
    pub(crate) k: f32,
}

/// `LEONIDA_UPSCALER_BOX_CLAMP`: unset, empty or an off word (`0` among
/// them): off; an on word: on with the defaults; `radius` (1 to
/// [`MAX_RADIUS`]) or `radius,k` (k of 0 or more). Anything else is read
/// as on with the defaults, with a warning.
pub(crate) fn parse_box(value: Option<&str>) -> (Option<BoxSettings>, Option<String>) {
    let Some(raw) = value else { return (None, None) };
    let said = raw.trim();
    let defaults = BoxSettings { radius: DEFAULT_RADIUS, k: DEFAULT_BOX_K };
    match said.to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => return (None, None),
        "on" | "true" | "yes" => return (Some(defaults), None),
        _ => {}
    }
    let mut parts = said.splitn(2, ',');
    let radius = parts.next().and_then(|r| r.trim().parse::<u32>().ok());
    let k = match parts.next() {
        None => Some(DEFAULT_BOX_K),
        Some(k) => k.trim().parse::<f32>().ok(),
    };
    match (radius, k) {
        (Some(radius), Some(k)) if (1..=MAX_RADIUS).contains(&radius) && k.is_finite() && k >= 0.0 => {
            (Some(BoxSettings { radius, k }), None)
        }
        _ => (
            Some(defaults),
            Some(format!(
                "{said:?} is not a radius of 1 to {MAX_RADIUS} (optionally `,` and a k of 0 or more); read as on with \
                 radius {DEFAULT_RADIUS} and k {DEFAULT_BOX_K}"
            )),
        ),
    }
}

/// The box clamp's switch, read once; its line said then.
pub(crate) fn box_settings() -> Option<BoxSettings> {
    static READ: OnceLock<Option<BoxSettings>> = OnceLock::new();
    *READ.get_or_init(|| {
        let (settings, warning) = parse_box(std::env::var("LEONIDA_UPSCALER_BOX_CLAMP").ok().as_deref());
        if let Some(w) = warning {
            tracing::warn!("LEONIDA_UPSCALER_BOX_CLAMP: {w}");
        }
        match settings {
            Some(s) => tracing::info!(
                radius = s.radius,
                k = s.k,
                "upscaler box clamp: on; a pixel brighter than the ring at `radius` around it (its highest luminance \
                 plus k times its range) is brought down to that before the upscaler (LEONIDA_UPSCALER_BOX_CLAMP)"
            ),
            None => tracing::debug!("upscaler box clamp: off (LEONIDA_UPSCALER_BOX_CLAMP)"),
        }
        settings
    })
}

/// Whether the pass runs: either rule asked. Both lines are said the first
/// time.
pub(crate) fn on() -> bool {
    let firefly = settings().is_some();
    box_settings().is_some() || firefly
}

/// Rec. 709 luminance, never below 0 (as the shader's `luma`).
#[cfg(test)]
pub(crate) fn luma(c: [f32; 4]) -> f32 {
    (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]).max(0.0)
}

/// What [`clamp`] did to a pixel.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Kept,
    Clamped,
    NotFinite,
}

/// The rule the shader runs, for one pixel `centre` and its neighbours
/// (those inside the render size, the centre not among them): a centre not
/// finite takes the colour of its brightest finite neighbour (black if
/// none); a centre whose luminance is above `floor` and above `k` times
/// its brightest finite neighbour's is scaled down to that neighbour's
/// luminance, its hue and alpha kept; any other is kept. Written again
/// here, for the tests.
#[cfg(test)]
pub(crate) fn clamp(centre: [f32; 4], neighbours: &[[f32; 4]], k: f32, floor: f32) -> ([f32; 4], Outcome) {
    let mut most = -1.0f32;
    let mut brightest = [0.0f32; 4];
    for n in neighbours.iter().filter(|n| n.iter().all(|v| v.is_finite())) {
        let l = luma(*n);
        if l > most {
            most = l;
            brightest = *n;
        }
    }
    if !centre.iter().all(|v| v.is_finite()) {
        return (brightest, Outcome::NotFinite);
    }
    let l = luma(centre);
    let most = most.max(0.0);
    if l > floor && l > k * most {
        let s = most / l;
        return ([centre[0] * s, centre[1] * s, centre[2] * s, centre[3]], Outcome::Clamped);
    }
    (centre, Outcome::Kept)
}

/// The box clamp's rule, for one pixel `centre` (finite: the firefly rule,
/// or else the brightest finite ring pixel, has replaced one that is not)
/// and its ring (those inside the render size): with `hi` and `lo` the
/// highest and lowest luminance of the ring's finite pixels, a centre whose
/// luminance is above `hi + k * (hi - lo)` is scaled down to it, its hue
/// and alpha kept. Kept when the ring has no finite pixel.
#[cfg(test)]
pub(crate) fn box_clamp(centre: [f32; 4], ring: &[[f32; 4]], k: f32) -> ([f32; 4], bool) {
    let mut hi = -1.0f32;
    let mut lo = f32::MAX;
    for n in ring.iter().filter(|n| n.iter().all(|v| v.is_finite())) {
        let l = luma(*n);
        hi = hi.max(l);
        lo = lo.min(l);
    }
    if hi < 0.0 {
        return (centre, false);
    }
    let bound = hi + k * (hi - lo);
    let l = luma(centre);
    if l > bound {
        let s = bound / l;
        return ([centre[0] * s, centre[1] * s, centre[2] * s, centre[3]], true);
    }
    (centre, false)
}

/// The ring at Chebyshev distance `r` around the origin, in the shader's
/// order: 8r offsets, each once.
#[cfg(test)]
pub(crate) fn ring(r: i32) -> Vec<[i32; 2]> {
    let mut out = Vec::new();
    for t in -r..r {
        out.extend([[t, -r], [r, t], [-t, r], [-r, -t]]);
    }
    out
}

/// The whole pass on an image of `w` by `h` (rows of pixels), inside a
/// render size of `render`, as the shader runs it: the pixels out, and how
/// many each rule changed (firefly, box).
#[cfg(test)]
pub(crate) fn run(
    image: &[[f32; 4]],
    w: usize,
    h: usize,
    render: [usize; 2],
    firefly: Option<Settings>,
    boxed: Option<BoxSettings>,
) -> (Vec<[f32; 4]>, u32, u32) {
    let at = |x: i32, y: i32| -> Option<[f32; 4]> {
        (x >= 0 && y >= 0 && (x as usize) < render[0] && (y as usize) < render[1]).then(|| image[y as usize * w + x as usize])
    };
    let mut out = image.to_vec();
    let (mut fireflies, mut boxes) = (0, 0);
    for y in 0..render[1].min(h) as i32 {
        for x in 0..render[0].min(w) as i32 {
            let mut c = image[y as usize * w + x as usize];
            if let Some(f) = firefly {
                let around: Vec<_> = ring(1).iter().filter_map(|d| at(x + d[0], y + d[1])).collect();
                let (o, what) = clamp(c, &around, f.k, f.floor);
                fireflies += u32::from(what != Outcome::Kept);
                c = o;
            }
            if let Some(b) = boxed {
                let around: Vec<_> = ring(b.radius as i32).iter().filter_map(|d| at(x + d[0], y + d[1])).collect();
                if !c.iter().all(|v| v.is_finite()) {
                    c = clamp(c, &around, f32::MAX, 0.0).0;
                    boxes += 1;
                }
                let (o, changed) = box_clamp(c, &around, b.k);
                boxes += u32::from(changed);
                c = o;
            }
            out[y as usize * w + x as usize] = c;
        }
    }
    (out, fireflies, boxes)
}

/// The pass, mirroring [`clamp`] then [`box_clamp`] ([`run`]). Constants:
/// the texture's size, the render size, k and the floor of the firefly
/// rule (`fire` 0 where it is off), the box rule's radius (0 where it is
/// off) and k. `t0` the title's colour, `u0` ours, `u1` the counts of
/// pixels changed (the firefly rule's at 0, the box rule's at 4).
pub(crate) const SHADER: &str = r"
cbuffer Constants : register(b0) {
    uint2 size;
    uint2 render;
    float k;
    float floor_luma;
    uint fire;
    uint radius;
    float box_k;
};
Texture2D<float4> colour : register(t0);
RWTexture2D<float4> clamped : register(u0);
RWByteAddressBuffer changed : register(u1);

bool finite4(float4 v) {
    uint4 e = asuint(v) & 0x7f800000u;
    return all(e != 0x7f800000u);
}

float luma(float4 c) {
    return max(dot(c.rgb, float3(0.2126, 0.7152, 0.0722)), 0.0);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    int2 p = int2(id.xy);
    float4 c = colour.Load(int3(p, 0));
    if (id.x >= render.x || id.y >= render.y) {
        clamped[id.xy] = c;
        return;
    }
    int2 last = int2(render) - 1;
    float4 o = c;
    bool change = false;
    if (fire != 0u) {
        float most = -1.0;
        float4 brightest = float4(0.0, 0.0, 0.0, 0.0);
        [unroll] for (int dy = -1; dy <= 1; dy++) {
            [unroll] for (int dx = -1; dx <= 1; dx++) {
                if (dx == 0 && dy == 0) {
                    continue;
                }
                int2 q = p + int2(dx, dy);
                if (any(q < 0) || any(q > last)) {
                    continue;
                }
                float4 n = colour.Load(int3(q, 0));
                if (!finite4(n)) {
                    continue;
                }
                float l = luma(n);
                if (l > most) {
                    most = l;
                    brightest = n;
                }
            }
        }
        if (!finite4(c)) {
            o = brightest;
            change = true;
        } else {
            float l = luma(c);
            most = max(most, 0.0);
            if (l > floor_luma && l > k * most) {
                o = float4(c.rgb * (most / l), c.a);
                change = true;
            }
        }
    }
    bool boxed = false;
    if (radius != 0u) {
        // The ring at Chebyshev distance r: four runs of 2r, each pixel once.
        int r = int(radius);
        float hi = -1.0;
        float lo = 3.402823e38;
        float4 brightest = float4(0.0, 0.0, 0.0, 0.0);
        [loop] for (int t = -r; t < r; t++) {
            int2 at[4] = { int2(t, -r), int2(r, t), int2(-t, r), int2(-r, -t) };
            [unroll] for (int s = 0; s < 4; s++) {
                int2 q = p + at[s];
                if (any(q < 0) || any(q > last)) {
                    continue;
                }
                float4 n = colour.Load(int3(q, 0));
                if (!finite4(n)) {
                    continue;
                }
                float l = luma(n);
                if (l > hi) {
                    hi = l;
                    brightest = n;
                }
                lo = min(lo, l);
            }
        }
        if (!finite4(o)) {
            o = brightest;
            boxed = true;
        }
        if (hi >= 0.0) {
            float bound = hi + box_k * (hi - lo);
            float l = luma(o);
            if (l > bound) {
                o = float4(o.rgb * (bound / l), o.a);
                boxed = true;
            }
        }
    }
    clamped[id.xy] = o;
    if (change) {
        changed.InterlockedAdd(0, 1u);
    }
    if (boxed) {
        changed.InterlockedAdd(4, 1u);
    }
}
";

/// The constants' 32-bit values.
const CONSTANTS: u32 = 9;
/// The pass's group: 8 by 8 pixels.
const GROUP: u32 = 8;
/// Views in our heap, used as a ring: a pass writes two (the colour's
/// shader view, our texture's unordered access view), which last until
/// its list has run.
const VIEWS: u32 = 64;
/// The state our texture rests in, as the upscalers read their inputs.
const REST: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);

/// Why the pass was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
/// Passes recorded since the last report.
static PASSES: AtomicU64 = AtomicU64::new(0);
/// When the count was last reported, and the count then.
static REPORTED: Mutex<Option<(Instant, [u32; 2])>> = Mutex::new(None);
const REPORT_EVERY: Duration = Duration::from_secs(60);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("upscaler firefly/box clamp: given up for the run; the upscaler gets the title's colour: {why}");
    }
}

/// What the pass records with.
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    /// The counts on the card (the firefly rule's, the box rule's: 8 bytes,
    /// unordered access) and their read-back copy, mapped for the run.
    count: ID3D12Resource,
    read_back: ID3D12Resource,
    seen: *const u32,
    texture: Mutex<Option<ID3D12Resource>>,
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

fn buffer(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: 256,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a buffer (zeroed: a committed resource).
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made)? };
    let made = made.ok_or_else(windows::core::Error::empty)?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Ok(made)
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        use windows::core::s;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        // t0, then u0.
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1)];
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
            // u1: the count, a root view.
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 1, RegisterSpace: 0 },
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
        let count = buffer(
            device,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COMMON,
        )?;
        let read_back = buffer(device, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST)?;
        // SAFETY: the description points at the live parameters and ranges;
        // the blob's bytes are used before it is dropped; plain creations
        // and queries; the read-back buffer's mapping, kept for the run.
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
                NumDescriptors: VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            let mut mapped: *mut c_void = std::ptr::null_mut();
            read_back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 8 }), Some(&mut mapped))?;
            if mapped.is_null() {
                return Err(windows::core::Error::empty());
            }
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                pipeline,
                count,
                read_back,
                seen: mapped.cast::<u32>().cast_const(),
                texture: Mutex::new(None),
            })
        }
    }

    /// Our texture for a colour of `desc`: the one there is if it has the
    /// colour's size and format, else a new one resting in [`REST`].
    fn texture(&self, device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> Option<ID3D12Resource> {
        let mut texture = self.texture.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = texture.as_ref() {
            // SAFETY: a live resource.
            let d = unsafe { t.GetDesc() };
            if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format) {
                return Some(t.clone());
            }
        }
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
            give_up(format!("the colour is no plain 2D texture ({desc:?})"));
            return None;
        }
        if !usable(device, desc.Format) {
            give_up(format!("the colour's format {} cannot be read and stored by shaders on this host", desc.Format.0));
            return None;
        }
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
        let result =
            unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &made_desc, REST, None, &mut made) };
        let made = match (result, made) {
            (Ok(()), Some(t)) => t,
            (result, _) => {
                give_up(format!("its texture ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
                return None;
            }
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
        tracing::info!(
            size = format_args!("{}x{}", desc.Width, desc.Height),
            format = desc.Format.0,
            "upscaler firefly clamp: a texture made for the colour's size and format"
        );
        *texture = Some(made.clone());
        Some(made)
    }

    /// The counts the card last copied back (a frame or two late): the
    /// firefly rule's, the box rule's.
    fn seen(&self) -> [u32; 2] {
        // SAFETY: the mapping of 8 aligned bytes kept for the run; the card
        // writes each count whole.
        unsafe { [self.seen.read_volatile(), self.seen.add(1).read_volatile()] }
    }
}

/// Whether shaders on the host can read `format` and store to it through
/// a typed unordered access view.
fn usable(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32)
    };
    asked.is_ok()
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_LOAD.0 != 0
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW.0 != 0
        && support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0 != 0
}

/// Where the switch is on: the pass recorded into `list` on `colour` (the
/// host texture of the title's colour, readable by shaders) for a render
/// size of `render`, and our texture to give the upscaler in its place (in
/// the non-pixel and pixel shader-resource state). None (the colour as it
/// is) where it is off or given up. The list keeps our texture; the
/// title's state is set again by its next draw or dispatch.
pub(crate) fn record(
    list: &HostList,
    state: &mut crate::draw::State,
    colour: &ID3D12Resource,
    render: [u32; 2],
) -> Option<ID3D12Resource> {
    let firefly = settings();
    let boxed = box_settings();
    if firefly.is_none() && boxed.is_none() {
        return None;
    }
    if GIVEN_UP.get().is_some() {
        return None;
    }
    let host = crate::host::host()?;
    let pass = pass(&host.device)?;
    // SAFETY: a live resource.
    let desc = unsafe { colour.GetDesc() };
    let texture = pass.texture(&host.device, &desc)?;
    let (width, height) = (desc.Width as u32, desc.Height);
    let constants: [u32; CONSTANTS as usize] = [
        width,
        height,
        render[0].min(width),
        render[1].min(height),
        firefly.map_or(0.0, |f| f.k).to_bits(),
        firefly.map_or(0.0, |f| f.floor).to_bits(),
        u32::from(firefly.is_some()),
        boxed.map_or(0, |b| b.radius),
        boxed.map_or(0.0, |b| b.k).to_bits(),
    ];
    let slot = pass.next.fetch_add(1, Relaxed) % (VIEWS / 2) * 2;
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
    let read = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
        },
    };
    let write = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: desc.Format,
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_UAV { MipSlice: 0, PlaneSlice: 0 } },
    };
    use crate::host::transition;
    crate::cardzones::own(list, "layer: upscaler firefly clamp");
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "upscaler firefly/box clamp (ours): the colour's outliers clamped into our texture".to_owned());
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; the colour, live, and our
    // texture, which the list keeps; our heap, root signature, pipeline
    // and buffers, live as long as the process; constants of the root
    // signature's count. The count buffer rests in common: promoted to
    // unordered access by the pass, as buffers are, and back to common at
    // the end of the list's run.
    unsafe {
        host.device.CreateShaderResourceView(colour, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(colour), "as the firefly clamp's view of the upscaler's colour");
        host.device.CreateUnorderedAccessView(&texture, None::<&ID3D12Resource>, Some(&write), cpu(1));
        crate::shows::wrote(cpu(1), Some(&texture), "as the firefly clamp's view of its texture");
        l.settle();
        l.ResourceBarrier(&[transition(&texture, REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        l.SetComputeRootUnorderedAccessView(2, pass.count.GetGPUVirtualAddress());
        l.Dispatch(width.div_ceil(GROUP), height.div_ceil(GROUP), 1);
        l.ResourceBarrier(&[
            transition(&texture, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, REST),
            transition(&pass.count, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE),
        ]);
        l.CopyBufferRegion(&pass.read_back, 0, &pass.count, 0, 8);
        l.ResourceBarrier(&[transition(&pass.count, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
    }
    list.keep(&texture);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
    report(pass.seen());
    Some(texture)
}

/// The counts a minute, at INFO, once a minute at most (the first report
/// a minute after the first pass): a line for each rule that is on.
fn report(seen: [u32; 2]) {
    let now = Instant::now();
    let mut last = REPORTED.lock().unwrap_or_else(|e| e.into_inner());
    let Some((at, before)) = *last else {
        *last = Some((now, seen));
        return;
    };
    let elapsed = now.saturating_duration_since(at);
    if elapsed < REPORT_EVERY {
        return;
    }
    *last = Some((now, seen));
    drop(last);
    let passes = PASSES.swap(0, Relaxed);
    if settings().is_some() {
        let clamped = seen[0].wrapping_sub(before[0]);
        tracing::info!(
            clamped,
            passes,
            per_pass = format_args!("{:.2}", f64::from(clamped) / passes.max(1) as f64),
            seconds = elapsed.as_secs(),
            "upscaler firefly clamp: pixels clamped since the last report (LEONIDA_UPSCALER_FIREFLY_CLAMP)"
        );
    }
    if box_settings().is_some() {
        let clamped = seen[1].wrapping_sub(before[1]);
        tracing::info!(
            clamped,
            passes,
            per_pass = format_args!("{:.2}", f64::from(clamped) / passes.max(1) as f64),
            seconds = elapsed.as_secs(),
            "upscaler box clamp: pixels clamped since the last report (LEONIDA_UPSCALER_BOX_CLAMP)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BoxSettings, DEFAULT_BOX_K, DEFAULT_FLOOR, DEFAULT_K, DEFAULT_RADIUS, MAX_RADIUS, Outcome, SHADER, Settings,
        box_clamp, clamp, luma, parse, parse_box, ring, run,
    };

    const DARK: [f32; 4] = [0.1, 0.1, 0.1, 1.0];

    #[test]
    fn the_switch_reads_off_on_a_ratio_and_a_floor() {
        let d = Some(Settings { k: DEFAULT_K, floor: DEFAULT_FLOOR });
        for off in [None, Some(""), Some("0"), Some(" off "), Some("no")] {
            assert_eq!(parse(off), (None, None), "{off:?}");
        }
        for on in ["1", "on", "TRUE", "yes "] {
            assert_eq!(parse(Some(on)), (d, None), "{on}");
        }
        assert_eq!(parse(Some("6")), (Some(Settings { k: 6.0, floor: DEFAULT_FLOOR }), None));
        assert_eq!(parse(Some("2.5, 0.25")), (Some(Settings { k: 2.5, floor: 0.25 }), None));
        for bad in ["0.5", "nope", "inf", "3,-1", "3,x"] {
            let (s, warning) = parse(Some(bad));
            assert_eq!(s, d, "{bad}");
            assert!(warning.is_some(), "{bad}");
        }
    }

    #[test]
    fn a_lone_bright_pixel_is_brought_down_to_its_brightest_neighbour_keeping_its_hue() {
        let mut around = [DARK; 8];
        around[3] = [0.5, 0.5, 0.5, 1.0];
        let centre = [40.0, 20.0, 10.0, 0.75];
        let (out, what) = clamp(centre, &around, 4.0, 1.0);
        assert_eq!(what, Outcome::Clamped);
        assert!((luma(out) - 0.5).abs() < 1e-5);
        // Hue kept: the channels' ratios, and the alpha, unchanged.
        assert!((out[0] / out[1] - 2.0).abs() < 1e-5 && (out[1] / out[2] - 2.0).abs() < 1e-5);
        assert_eq!(out[3], 0.75);
    }

    #[test]
    fn a_bright_pixel_with_a_bright_neighbour_or_below_the_floor_is_kept() {
        let mut around = [DARK; 8];
        around[0] = [10.0, 10.0, 10.0, 1.0];
        let centre = [30.0, 30.0, 30.0, 1.0];
        assert_eq!(clamp(centre, &around, 4.0, 1.0), (centre, Outcome::Kept));
        // Exactly k times: kept.
        assert_eq!(clamp([40.0, 40.0, 40.0, 1.0], &around, 4.0, 1.0).1, Outcome::Kept);
        // Dark surroundings, but the centre at or below the floor.
        let faint = [0.9, 0.9, 0.9, 1.0];
        assert_eq!(clamp(faint, &[[0.0; 4]; 8], 4.0, 1.0), (faint, Outcome::Kept));
    }

    #[test]
    fn values_not_finite_take_the_brightest_finite_neighbour() {
        let mut around = [DARK; 8];
        around[5] = [0.3, 0.6, 0.9, 1.0];
        around[6] = [f32::INFINITY, 0.0, 0.0, 1.0];
        let (out, what) = clamp([f32::NAN, 1.0, 1.0, 1.0], &around, 4.0, 1.0);
        assert_eq!((out, what), ([0.3, 0.6, 0.9, 1.0], Outcome::NotFinite));
        // A neighbour not finite is not the brightest: the centre is clamped
        // against the finite ones.
        let (_, what) = clamp([50.0, 50.0, 50.0, 1.0], &around, 4.0, 1.0);
        assert_eq!(what, Outcome::Clamped);
        // No finite neighbour (or none at all): black.
        assert_eq!(clamp([f32::INFINITY; 4], &[], 4.0, 1.0), ([0.0; 4], Outcome::NotFinite));
    }

    #[test]
    fn negative_colour_counts_as_no_light() {
        // All neighbours below zero: the brightest has luminance 0, so a
        // centre above the floor is brought to 0.
        let (out, what) = clamp([2.0, 2.0, 2.0, 1.0], &[[-1.0, -1.0, -1.0, 1.0]; 8], 4.0, 1.0);
        assert_eq!(what, Outcome::Clamped);
        assert_eq!(&out[..3], &[0.0, 0.0, 0.0]);
    }

    #[test]
    fn the_box_switch_reads_off_on_a_radius_and_a_k() {
        let d = Some(BoxSettings { radius: DEFAULT_RADIUS, k: DEFAULT_BOX_K });
        for off in [None, Some(""), Some("0"), Some(" off "), Some("no")] {
            assert_eq!(parse_box(off), (None, None), "{off:?}");
        }
        for on in ["on", "TRUE", "yes "] {
            assert_eq!(parse_box(Some(on)), (d, None), "{on}");
        }
        assert_eq!(parse_box(Some("1")), (Some(BoxSettings { radius: 1, k: DEFAULT_BOX_K }), None));
        assert_eq!(parse_box(Some("4, 0.5")), (Some(BoxSettings { radius: 4, k: 0.5 }), None));
        assert_eq!(parse_box(Some("2,0")), (Some(BoxSettings { radius: 2, k: 0.0 }), None));
        let too_wide = (MAX_RADIUS + 1).to_string();
        for bad in ["1.5", "nope", "-1", too_wide.as_str(), "2,-1", "2,x", "2,inf"] {
            let (s, warning) = parse_box(Some(bad));
            assert_eq!(s, d, "{bad}");
            assert!(warning.is_some(), "{bad}");
        }
    }

    #[test]
    fn the_ring_holds_each_pixel_at_the_distance_once() {
        for r in 1..=MAX_RADIUS as i32 {
            let mut got = ring(r);
            assert_eq!(got.len(), 8 * r as usize);
            assert!(got.iter().all(|d| d[0].abs().max(d[1].abs()) == r), "{r}");
            got.sort_unstable();
            got.dedup();
            assert_eq!(got.len(), 8 * r as usize, "{r}");
        }
    }

    #[test]
    fn the_box_rule_brings_a_pixel_down_to_the_ring_widened_by_its_range() {
        // Ring from 0.2 to 1.0: bound 1.0 + 0.25 * 0.8 = 1.2.
        let mut around = [[0.2, 0.2, 0.2, 1.0]; 8];
        around[2] = [1.0, 1.0, 1.0, 1.0];
        let (out, changed) = box_clamp([6.0, 3.0, 1.5, 0.5], &around, 0.25);
        assert!(changed);
        assert!((luma(out) - 1.2).abs() < 1e-5);
        assert!((out[0] / out[1] - 2.0).abs() < 1e-5 && out[3] == 0.5);
        // At or under the bound, or with no finite ring: kept.
        assert_eq!(box_clamp([1.2, 1.2, 1.2, 1.0], &around, 0.25), ([1.2, 1.2, 1.2, 1.0], false));
        assert_eq!(box_clamp([9.0; 4], &[[f32::NAN; 4]; 8], 0.25), ([9.0; 4], false));
        // Dark pixels are never raised.
        assert_eq!(box_clamp([0.0, 0.0, 0.0, 1.0], &around, 0.25), ([0.0, 0.0, 0.0, 1.0], false));
    }

    /// A background of luminance 0.05 to 0.15 (a fixed noise), `w` by `h`.
    fn noisy(w: usize, h: usize) -> Vec<[f32; 4]> {
        let mut seed = 0x2545_f491_u32;
        (0..w * h)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let v = 0.05 + 0.1 * (seed >> 8) as f32 / (1u32 << 24) as f32;
                [v, v, v, 1.0]
            })
            .collect()
    }

    const PLATE: [f32; 4] = [20.0, 18.0, 16.0, 1.0];

    #[test]
    fn a_bright_patch_of_twelve_pixels_in_noise_is_brought_down() {
        let (w, h) = (24, 20);
        let mut image = noisy(w, h);
        // 4 by 3 pixels at (10, 8).
        for y in 8..11 {
            for x in 10..14 {
                image[y * w + x] = PLATE;
            }
        }
        let boxed = Some(BoxSettings { radius: 4, k: DEFAULT_BOX_K });
        let (out, fireflies, boxes) = run(&image, w, h, [w, h], None, boxed);
        assert_eq!(fireflies, 0);
        assert!(boxes >= 12, "{boxes}");
        for y in 8..11 {
            for x in 10..14 {
                // Under 0.15 + 0.25 * 0.1, from about 18.3.
                assert!(luma(out[y * w + x]) < 0.18, "({x}, {y}): {:?}", out[y * w + x]);
            }
        }
        // The background keeps its level: at most a noise peak is evened
        // with its ring (never under its ring's highest pixel).
        let patch = |i: usize| (8..11).contains(&(i / w)) && (10..14).contains(&(i % w));
        assert!((0..w * h).filter(|&i| !patch(i)).all(|i| luma(out[i]) >= 0.05 && luma(image[i]) - luma(out[i]) < 0.1));
        // The 8-neighbour rule alone sees nothing (each pixel of the patch
        // has bright neighbours), nor does a ring through the patch: a
        // radius of 2 leaves the patch's inside as it was.
        let firefly = Some(Settings { k: DEFAULT_K, floor: DEFAULT_FLOOR });
        assert_eq!(run(&image, w, h, [w, h], firefly, None).1, 0);
        let (out, _, _) = run(&image, w, h, [w, h], None, Some(BoxSettings { radius: 2, k: DEFAULT_BOX_K }));
        assert!((8..11).all(|y| (10..14).any(|x| out[y * w + x] == PLATE)));
    }

    #[test]
    fn an_edge_and_a_thin_line_are_kept_at_the_default_k() {
        let (w, h) = (24, 20);
        for radius in 1..=MAX_RADIUS {
            let mut image = noisy(w, h);
            // A bright half (x 12 and on), and a one-pixel bright line
            // across the dark half (y 5).
            for y in 0..h {
                for x in 0..w {
                    if x >= 12 || y == 5 {
                        image[y * w + x] = PLATE;
                    }
                }
            }
            let boxed = Some(BoxSettings { radius, k: DEFAULT_BOX_K });
            let (out, _, _) = run(&image, w, h, [w, h], None, boxed);
            // Every bright pixel as it was (a noise peak of the dark half
            // may be evened with its ring).
            for i in (0..w * h).filter(|&i| image[i] == PLATE) {
                assert_eq!(out[i], PLATE, "radius {radius}, ({}, {})", i % w, i / w);
            }
        }
    }

    #[test]
    fn a_light_as_small_as_the_radius_is_dimmed_too() {
        // The compromise: a real 2x2 light is no different from a patch.
        let (w, h) = (16, 16);
        let mut image = noisy(w, h);
        for (x, y) in [(7, 7), (8, 7), (7, 8), (8, 8)] {
            image[y * w + x] = PLATE;
        }
        let light = [(7, 7), (8, 7), (7, 8), (8, 8)].map(|(x, y)| y * w + x);
        let boxed = Some(BoxSettings { radius: 2, k: DEFAULT_BOX_K });
        let out = run(&image, w, h, [w, h], None, boxed).0;
        assert!(light.iter().all(|&i| luma(out[i]) < 0.2));
        // At radius 1 each pixel of it has others in its ring: kept.
        let boxed = Some(BoxSettings { radius: 1, k: DEFAULT_BOX_K });
        let out = run(&image, w, h, [w, h], None, boxed).0;
        assert!(light.iter().all(|&i| out[i] == PLATE));
    }

    #[test]
    fn both_rules_combine_and_outside_the_render_size_is_copied() {
        let (w, h) = (16, 12);
        let mut image = noisy(w, h);
        image[5 * w + 5] = [f32::NAN, 0.0, 0.0, 1.0];
        image[5 * w + 9] = [50.0, 50.0, 50.0, 1.0];
        // Outside the render size (x 12 and on): left as is.
        image[3 * w + 13] = [50.0, 50.0, 50.0, 1.0];
        let firefly = Some(Settings { k: DEFAULT_K, floor: DEFAULT_FLOOR });
        let boxed = Some(BoxSettings { radius: 2, k: DEFAULT_BOX_K });
        let (out, fireflies, _) = run(&image, w, h, [12, h], firefly, boxed);
        // The firefly rule takes both (the value not finite, the lone pixel).
        assert_eq!(fireflies, 2);
        assert!(out[5 * w + 5].iter().all(|v| v.is_finite()) && luma(out[5 * w + 9]) < 0.2);
        assert_eq!(out[3 * w + 13], image[3 * w + 13]);
        // The box rule alone takes the value not finite too.
        let (out, fireflies, boxes) = run(&image, w, h, [12, h], None, boxed);
        assert!(fireflies == 0 && boxes >= 2);
        assert!(out[5 * w + 5].iter().all(|v| v.is_finite()) && luma(out[5 * w + 9]) < 0.2);
    }

    #[cfg(windows)]
    #[test]
    fn the_shader_compiles() {
        crate::host::compile(SHADER, windows::core::s!("main"), windows::core::s!("cs_5_1")).expect("the firefly shader");
    }
}
