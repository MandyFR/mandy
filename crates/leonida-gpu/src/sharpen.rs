//! Sharpening of the upscaled picture, one strength for whichever upscaler
//! answers the title's (the layer's settings, [`ask`]): FSR sharpens with
//! its own RCAS, given the strength in its dispatch (`crate::fsr`); DLSS
//! has no sharpening of its own, so an NVIDIA Image Scaling pass of ours in
//! its sharpen-only mode runs on DLSS's output, in the title's list where
//! the dispatch stands. With the title's own upscaler nothing is sharpened.
//!
//! The title sharpens neither: its FidelityFX dispatch asks for none (the
//! FSR object's sharpness, 0 from its constructor), and its own sharpening
//! pass runs only below upscaler mode 2, so never with TAA2 (6) or
//! FidelityFX (7). Off
//! by default, as on the console.
//!
//! # The pass ([`record`])
//!
//! NVIDIA's sources (Image Scaling SDK 1.0.3, MIT: `nis/LICENSE.txt`),
//! unchanged, `NVSharpen` with the options NVIDIA's `NISOptimizer` gives
//! sharpening alone on its own cards (DLSS runs on no other), compiled by
//! `D3DCompile` at the first pass (`crate::host::compile`, cs_5_1; NIS's
//! HLSL 5 path takes both compilers it may be, Microsoft's and Wine's
//! vkd3d-shader). NIS reads one texture and writes another; DLSS wrote the
//! title's output, so the output's first subresource is copied into a
//! texture of ours (made for its size and format, again when they change)
//! and NIS writes from that back into the output. The output stands in the
//! unordered access layout the title hands it in (`crate::dlss` `output`):
//! it is taken to the copy's layout and back around the copy, and NIS
//! writes it there. Our texture rests in the common layout, which holds
//! the shader's read, and is taken to the copy's layout and back around
//! the copy; those barriers order the copy after the previous pass's read
//! and before this one's. Root
//! signature, pipeline and the shader-visible heap of the two views are
//! ours; the title's next draw or dispatch sets its own again
//! (`crate::draw::State::after_foreign`, as after NGX).
//!
//! The mode follows the context's FFX_HDR. With it the upscaler's output
//! is linear and scene-referred (the title's tone mapping comes after it):
//! NIS's linear HDR mode, which sharpens the square root of the luminance
//! and scales the colour by the change, never below 0, and with no clamp
//! (its clamp, at 12.5, would cut the highlights the tone mapping has yet
//! to compress). Without it the input is in [0, 1], as FSR takes it: the
//! SDR mode, which adds the change to each channel, clamped to [0, 1].
//! Not known: where the title's unexposed values lie against the scale
//! NIS's linear mode is tuned for (1.0 is 80 nits, 12.5 is 1000); its edge
//! threshold and its luminance ramp are absolute, its correction relative.
//!
//! # Contrast adaptive sharpening ([`Sharpener::Cas`])
//!
//! `LEONIDA_SHARPENING_MODE=cas` runs, in the same place and on the same
//! copy, a contrast adaptive sharpening of ours instead of NIS: the
//! algorithm AMD published as FidelityFX CAS (MIT), written again here
//! ([`CAS`]), at the same strength scale (0 off; above it, CAS's own
//! sharpness). Each channel is sharpened by its four cross neighbours
//! with a negative weight that the 3x3 minimum and maximum bring down
//! where the picture is near black or near its top, so a bright pixel is
//! hardly sharpened. CAS takes values in [0, 1]: in SDR the input is
//! clamped there; in linear HDR each pixel is brought there by
//! `c / (1 + max(c))` and taken back after (the reversible mapping
//! temporal filters use), which is not exact to the bit on a flat area.
//!
//! # The isolated-pixel guard (`LEONIDA_SHARPEN_ISOLATED_GUARD`)
//!
//! With `LEONIDA_SHARPEN_ISOLATED_GUARD=1`, a pixel whose linear luminance
//! is above [`GUARD_FLOOR`] and above [`GUARD_RATIO`] times its brightest
//! 3x3 neighbour's is left as it is: the lone over-bright pixels the
//! ray-traced reflections leave were made into visible stars by NIS
//! (measured on a 5090: 0.56 stars a frame at strength 0.1, 0.01 without
//! sharpening). Under NIS the pixel's sharpening is set to 0 (its
//! neighbours are sharpened as before); under CAS the pixel is written as
//! it was read. A pixel on the picture's edge is its own neighbour (the
//! edge repeats), so is never isolated. A variant of each shader, compiled
//! only when the switch is on: off, the shaders are the ones without it.
//! Not applied under FSR, whose sharpening is its own RCAS (`crate::fsr`).
//!
//! A failure (the compiler, the host's objects, a format the host cannot
//! sample or store) is said once and gives the pass up for the run: the
//! picture stays as DLSS made it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::barriers::{ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, LAYOUT_COMMON, LAYOUT_UNORDERED_ACCESS};
use crate::host::HostList;

/// The strength asked for, 0 (off) to 1, as an `f32`'s bits.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// Asks for a strength, 0 (off) to 1; taken at the next dispatch.
pub fn ask(strength: f64) {
    let s = if strength.is_finite() { strength.clamp(0.0, 1.0) as f32 } else { 0.0 };
    ASKED.store(s.to_bits(), Relaxed);
}

/// The strength asked for, 0 (off) to 1.
pub fn strength() -> f32 {
    f32::from_bits(ASKED.load(Relaxed))
}

/// Which sharpening of ours runs on DLSS's picture
/// (`LEONIDA_SHARPENING_MODE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharpener {
    /// NVIDIA Image Scaling's sharpen-only mode (the default).
    Nis,
    /// Contrast adaptive sharpening ([`CAS`]).
    Cas,
}

/// `LEONIDA_SHARPENING_MODE`'s value: `cas` or `nis` (any case, spaces
/// around left out); unset is NIS, anything else NIS and a word for the
/// log.
fn parse_sharpener(value: Option<&str>) -> (Sharpener, Option<String>) {
    match value.map(str::trim) {
        None | Some("") => (Sharpener::Nis, None),
        Some(v) if v.eq_ignore_ascii_case("nis") => (Sharpener::Nis, None),
        Some(v) if v.eq_ignore_ascii_case("cas") => (Sharpener::Cas, None),
        Some(v) => (Sharpener::Nis, Some(format!("LEONIDA_SHARPENING_MODE={v:?} is neither nis nor cas; NIS is used"))),
    }
}

/// The sharpening of ours, read once from `LEONIDA_SHARPENING_MODE`.
pub fn sharpener() -> Sharpener {
    static MODE: OnceLock<Sharpener> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("LEONIDA_SHARPENING_MODE").ok();
        let (mode, warning) = parse_sharpener(value.as_deref());
        if let Some(w) = warning {
            tracing::warn!("sharpening: {w}");
        }
        tracing::info!(mode = ?mode, "sharpening: the pass of ours on DLSS's picture (LEONIDA_SHARPENING_MODE)");
        mode
    })
}

/// `LEONIDA_SHARPEN_ISOLATED_GUARD`'s value turns the guard on: `1`, `on`,
/// `true` or `yes` (any case, spaces around left out).
fn parse_guard(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| ["1", "on", "true", "yes"].iter().any(|on| v.eq_ignore_ascii_case(on)))
}

/// Whether the isolated-pixel guard is on, read once from
/// `LEONIDA_SHARPEN_ISOLATED_GUARD` (off by default).
pub fn guard() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_guard(std::env::var("LEONIDA_SHARPEN_ISOLATED_GUARD").ok().as_deref());
        tracing::info!(on, "sharpening: isolated-pixel guard (LEONIDA_SHARPEN_ISOLATED_GUARD)");
        on
    })
}

/// The guard's ratio: a pixel above this many times its brightest 3x3
/// neighbour's linear luminance is isolated.
pub(crate) const GUARD_RATIO: f32 = 2.0;
/// The guard's floor, in linear luminance (Rec. 709): a pixel at or below
/// it is never isolated, so the near-black noise is sharpened as before.
pub(crate) const GUARD_FLOOR: f32 = 1.0 / 64.0;

/// The guard's rule, which both shaders run: a pixel of linear luminance
/// `centre` whose brightest 3x3 neighbour has `brightest` (negative taken
/// as 0) is left unsharpened. Written again here, for the tests.
#[cfg(test)]
pub(crate) fn isolated(centre: f32, brightest: f32) -> bool {
    centre > GUARD_FLOOR && centre > GUARD_RATIO * brightest.max(0.0)
}

/// A shader of the pass: which sharpener, linear HDR or SDR, with the
/// guard or not. Each is compiled at its first use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Variant {
    sharpener: Sharpener,
    hdr: bool,
    guard: bool,
}

/// How many [`Variant`]s there are.
const VARIANTS: usize = 8;

impl Variant {
    fn index(self) -> usize {
        usize::from(self.hdr) | usize::from(self.guard) << 1 | usize::from(self.sharpener == Sharpener::Cas) << 2
    }

    /// The pixels a thread group writes, across and down.
    fn block(self) -> u32 {
        match self.sharpener {
            Sharpener::Nis => BLOCK,
            Sharpener::Cas => CAS_GROUP,
        }
    }

    /// The root constants (the root signature's count; those after the
    /// shader's own are 0) for a `width` x `height` picture at `strength`.
    fn constants(self, strength: f32, width: u32, height: u32) -> [u32; CONSTANTS as usize] {
        let mut out = [0u32; CONSTANTS as usize];
        match self.sharpener {
            Sharpener::Nis => {
                let c = config(strength, width, height, self.hdr);
                // SAFETY: `Config` is 28 plain 32-bit values (asserted at
                // CONSTANTS).
                out = unsafe { std::mem::transmute::<Config, [u32; CONSTANTS as usize]>(c) };
            }
            Sharpener::Cas => {
                out[0] = cas_peak(strength).to_bits();
                out[1] = width;
                out[2] = height;
            }
        }
        out
    }

    /// The shader's source, or why it cannot be made.
    fn source(self) -> Result<String, String> {
        let guard = format!(
            "#define LEONIDA_ISOLATED_GUARD {}\n#define LEONIDA_GUARD_RATIO {:?}\n#define LEONIDA_GUARD_FLOOR {:?}\n",
            u8::from(self.guard),
            GUARD_RATIO,
            GUARD_FLOOR
        );
        match self.sharpener {
            Sharpener::Cas => Ok(format!("#define LEONIDA_HDR {}\n{guard}{CAS}", u8::from(self.hdr))),
            Sharpener::Nis if !self.guard => Ok(source(self.hdr)),
            Sharpener::Nis => {
                let plain = source(self.hdr);
                if plain.matches(NIS_GUARD_AT).count() != 1 || plain.matches(NIS_USM).count() != 1 {
                    return Err("NIS's source is not the one the guard is written into".to_owned());
                }
                Ok(guard
                    + &plain
                        .replacen(NIS_GUARD_AT, &(NIS_GUARD.to_owned() + NIS_GUARD_AT), 1)
                        .replacen(NIS_USM, NIS_USM_GUARDED, 1))
            }
        }
    }
}

/// Where NIS's sharpen-only pass starts, and its sharpening of a pixel's
/// luminance: the guard goes in front of the one and around the other (no
/// change made to NIS's files).
const NIS_GUARD_AT: &str = "void NVSharpen(NVU2 blockIdx, NVU threadIdx)";
const NIS_USM: &str = "const NVF usmY = (dirUSM.x * w.x + dirUSM.y * w.y + dirUSM.z * w.z + dirUSM.w * w.w);";
const NIS_USM_GUARDED: &str =
    "const NVF usmY = LeonidaGuard(p, (dirUSM.x * w.x + dirUSM.y * w.y + dirUSM.z * w.z + dirUSM.w * w.w));";
/// The guard (the rule of `isolated`) on NIS's 5x5 luminances (`p`, the pixel at
/// [2][2]), which are the square root of the luminance, scaled, in linear
/// HDR mode and the luminance in SDR.
const NIS_GUARD: &str = r"
NVF LeonidaLinearY(NVF y)
{
#if NIS_HDR_MODE == NIS_HDR_MODE_LINEAR
    const NVF s = max(y, 0.0f) / kHDRCompressionFactor;
    return s * s;
#else
    return y;
#endif
}

NVF LeonidaGuard(NVF p[5][5], NVF usmY)
{
    const NVF most = max(max(max(p[1][1], p[1][2]), max(p[1][3], p[2][1])),
                         max(max(p[2][3], p[3][1]), max(p[3][2], p[3][3])));
    const NVF centre = LeonidaLinearY(p[2][2]);
    const NVF brightest = LeonidaLinearY(max(most, 0.0f));
    return (centre > LEONIDA_GUARD_FLOOR && centre > LEONIDA_GUARD_RATIO * brightest) ? 0.0f : usmY;
}

";

/// Pixels a CAS thread group writes, across and down (one a thread).
const CAS_GROUP: u32 = 8;

/// Under this strength both filters are weakened evenly, down to nothing at 0.
const FAINT: f32 = 0.1;

/// The strength a filter's own scale is read at for `strength` (0..1), and the part of what it then adds that is kept.
/// Both scales begin far from nothing: NIS's correction at their 0.05 is still five sixths of that at 0.1, and CAS's
/// weight 98 %. So a strength under [`FAINT`] is [`FAINT`]'s, that much weaker; from there on the scales are as they were.
fn faint(strength: f32) -> (f32, f32) {
    let s = strength.clamp(0.0, 1.0);
    if s < FAINT { (FAINT, s / FAINT) } else { (s, 1.0) }
}

/// CAS's weight of the cross neighbours at full amplitude, from the
/// strength (0..1): from AMD's -1/8 at its 0 to -1/5 at 1, weaker under [`FAINT`].
pub(crate) fn cas_peak(strength: f32) -> f32 {
    let (s, part) = faint(strength);
    -part / (8.0 + (5.0 - 8.0) * s)
}

/// Contrast adaptive sharpening (after AMD FidelityFX CAS, MIT: the
/// algorithm, written again here), with the isolated-pixel guard.
/// Constants: CAS's peak weight ([`cas_peak`]), the picture's width and
/// height. `t0` our copy, `u0` the output. Options set ahead of it:
/// `LEONIDA_HDR`, `LEONIDA_ISOLATED_GUARD`, `LEONIDA_GUARD_RATIO`,
/// `LEONIDA_GUARD_FLOOR`.
pub(crate) const CAS: &str = r"
cbuffer Constants : register(b0)
{
    float peak;
    uint width;
    uint height;
};

Texture2D<float4> picture : register(t0);
RWTexture2D<float4> sharpened : register(u0);

float luma(float3 c)
{
    return max(dot(c, float3(0.2126f, 0.7152f, 0.0722f)), 0.0f);
}

// Into [0, 1]: clamped in SDR, c / (1 + max(c)) in linear HDR.
float3 tone(float3 c)
{
#if LEONIDA_HDR
    c = max(c, 0.0f);
    return c / (1.0f + max(c.r, max(c.g, c.b)));
#else
    return saturate(c);
#endif
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= width || id.y >= height)
        return;
    const int2 at = int2(id.xy);
    const int2 last = int2(width - 1, height - 1);
    // 0 1 2 / 3 4 5 / 6 7 8, the pixel at 4; the edges repeat.
    float3 raw[9];
    [unroll] for (int k = 0; k < 9; ++k)
    {
        const int2 q = clamp(at + int2(k % 3 - 1, k / 3 - 1), int2(0, 0), last);
        raw[k] = picture.Load(int3(q, 0)).rgb;
    }
    const float4 centre = picture.Load(int3(at, 0));
#if LEONIDA_ISOLATED_GUARD
    float most = 0.0f;
    [unroll] for (int n = 0; n < 9; ++n)
    {
        if (n != 4)
            most = max(most, luma(raw[n]));
    }
    const float y = luma(centre.rgb);
    if (y > LEONIDA_GUARD_FLOOR && y > LEONIDA_GUARD_RATIO * most)
    {
        sharpened[at] = centre;
        return;
    }
#endif
    float3 t[9];
    [unroll] for (int j = 0; j < 9; ++j)
        t[j] = tone(raw[j]);
    // The cross's minimum and maximum, plus the whole 3x3's.
    float3 mn = min(min(min(t[1], t[3]), min(t[4], t[5])), t[7]);
    float3 mx = max(max(max(t[1], t[3]), max(t[4], t[5])), t[7]);
    mn += min(min(min(mn, t[0]), min(t[2], t[6])), t[8]);
    mx += max(max(max(mx, t[0]), max(t[2], t[6])), t[8]);
    // Room to the nearer of 0 and the top, over the maximum.
    const float3 amp = sqrt(saturate(min(mn, 2.0f - mx) / max(mx, 1.0e-6f)));
    const float3 w = amp * peak;
    float3 o = saturate((w * (t[1] + t[3] + t[5] + t[7]) + t[4]) / (1.0f + 4.0f * w));
#if LEONIDA_HDR
    o = o / max(1.0f - max(o.r, max(o.g, o.b)), 1.0f / 65504.0f);
#endif
    sharpened[at] = float4(o, centre.a);
}
";

const NIS_MAIN: &str = include_str!("nis/NIS_Main.hlsl");
const NIS_SCALER: &str = include_str!("nis/NIS_Scaler.h");

/// `NISOptimizer` (`NIS_Config.h`) for sharpening alone on NVIDIA's cards:
/// 32 by 32 pixels to a group of 128 threads.
const BLOCK: u32 = 32;
const THREADS: u32 = 128;

/// Views in our heap, used as a ring: a pass writes two (our texture's
/// shader view, the output's unordered access view), which last until its
/// list has run.
const VIEWS: u32 = 64;

/// The first subresource, as a barrier's range.
const FIRST: [u32; 6] = [0; 6];

/// Why the pass was given up for the run.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
/// The frame of the last DLSS evaluation ([`record`]; 0: none yet) and
/// whether it was HDR.
static LAST_DLSS: AtomicU64 = AtomicU64::new(0);
static HDR: AtomicBool = AtomicBool::new(false);
/// Passes recorded since the last report; copies of the output made since
/// the start.
static PASSES: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("sharpening: the pass of ours given up for the run; DLSS's picture is not sharpened: {why}");
    }
}

/// `NISConfig` (`NIS_Config.h`), the shader's constants in their order
/// (read by the shader alone, from the bytes).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Config {
    detect_ratio: f32,
    detect_thres: f32,
    min_contrast_ratio: f32,
    ratio_norm: f32,
    contrast_boost: f32,
    eps: f32,
    sharp_start_y: f32,
    sharp_scale_y: f32,
    sharp_strength_min: f32,
    sharp_strength_scale: f32,
    sharp_limit_min: f32,
    sharp_limit_scale: f32,
    scale: [f32; 2],
    dst_norm: [f32; 2],
    src_norm: [f32; 2],
    input_viewport: [u32; 4],
    output_viewport: [u32; 4],
    reserved: [f32; 2],
}

/// The constants' 32-bit values.
const CONSTANTS: u32 = (size_of::<Config>() / 4) as u32;
const _: () = assert!(CONSTANTS == 28);

/// `NVSharpenUpdateConfig` (`NIS_Config.h`) for the whole of a `width` x
/// `height` texture, sharpness `sharpness`, linear HDR (`hdr`) or SDR.
fn config(sharpness: f32, width: u32, height: u32, hdr: bool) -> Config {
    let (sharpness, part) = faint(sharpness);
    let slider = sharpness - 0.5;
    // Different scales below and above the middle: 0 sharpens nothing, 1
    // not too much.
    let (max_scale, min_scale, limit_scale) = if slider >= 0.0 { (1.25, 1.25, 1.25) } else { (1.75, 1.0, 1.0) };
    let (detect_thres, min_contrast, max_contrast, start_y, end_y) =
        if hdr { (32.0 / 1024.0, 1.5, 5.0, 0.3, 0.5) } else { (64.0 / 1024.0, 2.0, 10.0, 0.45, 0.9) };
    let (strength_min, strength_max, limit_min, limit_max) = if hdr {
        (
            (0.4 + slider * min_scale * 1.1f32).max(0.0),
            2.2 + slider * max_scale * 1.8,
            (0.10 + slider * limit_scale * 0.28f32).max(0.06),
            0.6 + slider * limit_scale * 0.6,
        )
    } else {
        (
            (0.4 + slider * min_scale * 1.2f32).max(0.0),
            1.6 + slider * max_scale * 1.8,
            (0.14 + slider * limit_scale * 0.32f32).max(0.1),
            0.5 + slider * limit_scale * 0.6,
        )
    };
    let norm = [1.0 / width as f32, 1.0 / height as f32];
    Config {
        detect_ratio: 2.0 * 1127.0 / 1024.0,
        detect_thres,
        min_contrast_ratio: min_contrast,
        ratio_norm: 1.0 / (max_contrast - min_contrast),
        contrast_boost: 1.0,
        eps: 1.0 / 255.0,
        sharp_start_y: start_y,
        sharp_scale_y: 1.0 / (end_y - start_y),
        sharp_strength_min: strength_min * part,
        sharp_strength_scale: (strength_max - strength_min) * part,
        sharp_limit_min: limit_min * part,
        sharp_limit_scale: (limit_max - limit_min) * part,
        scale: [1.0, 1.0],
        dst_norm: norm,
        src_norm: norm,
        input_viewport: [0, 0, width, height],
        output_viewport: [0, 0, width, height],
        reserved: [0.0; 2],
    }
}

/// The shader's source: NIS's options ahead of its main file, its header
/// in the place the main file includes it.
fn source(hdr: bool) -> String {
    let options = format!(
        "#define NIS_SCALER 0\n#define NIS_HDR_MODE {}\n#define NIS_CLAMP_OUTPUT {}\n#define NIS_BLOCK_WIDTH {BLOCK}\n\
         #define NIS_BLOCK_HEIGHT {BLOCK}\n#define NIS_THREAD_GROUP_SIZE {THREADS}\n",
        u8::from(hdr),
        u8::from(!hdr)
    );
    options + &NIS_MAIN.replacen("#include \"NIS_Scaler.h\"", NIS_SCALER, 1)
}

/// What the pass records with: the heap of its views, the root signature,
/// a pipeline for each [`Variant`] (made at its first pass, None if it
/// could not be), and our texture.
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    pipelines: [OnceLock<Option<ID3D12PipelineState>>; VARIANTS],
    copy: Mutex<Option<ID3D12Resource>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    static PASS: OnceLock<Option<Pass>> = OnceLock::new();
    PASS.get_or_init(|| Pass::new(device).map_err(|e| give_up(format!("its heap or root signature ({e})"))).ok())
        .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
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
        ];
        // s0: NIS's `samplerLinearClamp`.
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameters, ranges and
        // sampler; the blob's bytes are used before it is dropped; plain
        // heap creation and queries.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: VIEWS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
                root,
                pipelines: std::array::from_fn(|_| OnceLock::new()),
                copy: Mutex::new(None),
            })
        }
    }

    /// The pipeline of `variant`.
    fn pipeline(&self, device: &ID3D12Device, variant: Variant) -> Option<&ID3D12PipelineState> {
        self.pipelines[variant.index()]
            .get_or_init(|| {
                let made = self.make(device, variant);
                made.map_err(|e| give_up(format!("its pipeline, {variant:?} ({e})"))).ok()
            })
            .as_ref()
    }

    fn make(&self, device: &ID3D12Device, variant: Variant) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let source = variant.source().map_err(|e| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e))?;
        let code = crate::host::compile(&source, s!("main"), s!("cs_5_1"))?;
        // SAFETY: the description points at the live code and root
        // signature through the call.
        unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
        }
    }

    /// Our texture for an output of `desc`: the one there is if it has the
    /// output's size and format, else a new one in the common layout.
    fn copy(&self, device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC, variant: Variant) -> Option<ID3D12Resource> {
        let mut copy = self.copy.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = copy.as_ref() {
            // SAFETY: a live resource.
            let d = unsafe { c.GetDesc() };
            if (d.Width, d.Height, d.Format) == (desc.Width, desc.Height, desc.Format) {
                return Some(c.clone());
            }
        }
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || desc.DepthOrArraySize != 1 || desc.SampleDesc.Count != 1 {
            give_up(format!("the output is no plain 2D texture ({desc:?})"));
            return None;
        }
        if !usable(device, desc.Format) {
            give_up(format!("the output's format {} cannot be sampled and stored by shaders on this host", desc.Format.0));
            return None;
        }
        let made_desc = D3D12_RESOURCE_DESC {
            MipLevels: 1,
            Alignment: 0,
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_NONE,
            ..*desc
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: plain creation of a texture; the common state is the
        // common layout.
        let result = unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &made_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut made,
            )
        };
        let made = match (result, made) {
            (Ok(()), Some(t)) => t,
            (result, _) => {
                give_up(format!("a copy of the output ({}x{}, format {}: {result:?})", desc.Width, desc.Height, desc.Format.0));
                return None;
            }
        };
        crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
        MADE.fetch_add(1, Relaxed);
        tracing::info!(
            size = format_args!("{}x{}", desc.Width, desc.Height),
            format = desc.Format.0,
            mode = if variant.hdr { "linear HDR" } else { "SDR" },
            sharpener = ?variant.sharpener,
            isolated_guard = variant.guard,
            strength = strength(),
            "sharpening: ours on DLSS's picture; a copy of the output made for its size and format"
        );
        *copy = Some(made.clone());
        Some(made)
    }
}

/// Whether shaders on the host can sample `format` and store to it through
/// a typed unordered access view.
fn usable(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
    // SAFETY: a plain query into a struct of its size.
    let asked = unsafe {
        device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut support).cast(), size_of_val(&support) as u32)
    };
    asked.is_ok()
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE.0 != 0
        && support.Support1.0 & D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW.0 != 0
        && support.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE.0 != 0
}

/// A DLSS evaluation (or a frame of XeSS's, `crate::xess`) was recorded into
/// `list` (`crate::dlss` `dispatch`),
/// writing `output` (the host texture of the title's output) in linear HDR
/// (`hdr`, the context's FFX_HDR) or not: where a strength is asked, the
/// pass is recorded behind it (module comment), and the title's state is
/// set again by its next draw or dispatch.
pub(crate) fn record(list: &HostList, state: &mut crate::draw::State, output: *mut c_void, hdr: bool) {
    LAST_DLSS.store(crate::frame::current().max(1), Relaxed);
    HDR.store(hdr, Relaxed);
    let strength = strength();
    if strength <= 0.0 || GIVEN_UP.get().is_some() {
        return;
    }
    // SAFETY: the host texture of the title's output, alive while the
    // title's resource is, through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&output) }) else { return };
    let Some(host) = crate::host::host() else { return };
    let Some(pass) = pass(&host.device) else { return };
    let variant = Variant { sharpener: sharpener(), hdr, guard: guard() };
    let Some(pipeline) = pass.pipeline(&host.device, variant) else { return };
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    let Some(copy) = pass.copy(&host.device, &desc, variant) else { return };
    let (width, height) = (desc.Width as u32, desc.Height);
    let constants = variant.constants(strength, width, height);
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
    let location = |texture: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer the location never releases.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    let [output_there, output_back] = crate::barriers::around(output, FIRST, LAYOUT_UNORDERED_ACCESS, ACCESS_COPY_SOURCE);
    let [copy_there, copy_back] = crate::barriers::around(&copy, FIRST, LAYOUT_COMMON, ACCESS_COPY_DEST);
    crate::cardzones::own(list, match variant.sharpener {
        Sharpener::Nis => "layer: NIS sharpening of DLSS's picture",
        Sharpener::Cas => "layer: CAS sharpening of DLSS's picture",
    });
    #[cfg(feature = "diagnostics")]
    list.note_op(|| format!("{:?} sharpening (ours): DLSS's output copied, sharpened back into it", variant.sharpener));
    let l = &list.list;
    // SAFETY: an open list; slots of our heap; the output, live, and our
    // texture, which the list keeps; our heap, root signature and pipeline,
    // live as long as the process; constants of the root signature's count.
    unsafe {
        host.device.CreateShaderResourceView(&copy, Some(&read), cpu(0));
        crate::shows::wrote(cpu(0), Some(&copy), "as NIS's view of its copy of the upscaled picture");
        host.device.CreateUnorderedAccessView(output, None::<&ID3D12Resource>, Some(&write), cpu(1));
        crate::shows::wrote(cpu(1), Some(output), "as NIS's view of the upscaled picture");
        l.textures(&[output_there, copy_there]);
        l.CopyTextureRegion(&location(&copy), 0, 0, 0, &location(output), None);
        l.textures(&[output_back, copy_back]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, (&raw const constants).cast(), 0);
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        l.Dispatch(width.div_ceil(variant.block()), height.div_ceil(variant.block()), 1);
    }
    list.keep(&copy);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
}

/// For the settings menu: which sharpener runs, or why none.
pub fn status() -> String {
    if strength() <= 0.0 {
        return leonida_core::i18n::text("status.sharpen_off").to_owned();
    }
    let cas = sharpener() == Sharpener::Cas;
    if let Some(why) = GIVEN_UP.get() {
        let key = if cas { "status.sharpen_cas_failed" } else { "status.sharpen_nis_failed" };
        return leonida_core::i18n::format(key, &[why]);
    }
    match crate::dlss::upscaler() {
        crate::dlss::DLSS if LAST_DLSS.load(Relaxed) != 0 => {
            let mode = if HDR.load(Relaxed) {
                leonida_core::i18n::text("status.sharpen_mode_hdr")
            } else {
                "SDR"
            };
            let key = if cas { "status.sharpen_cas_mode" } else { "status.sharpen_nis_mode" };
            leonida_core::i18n::format(key, &[&mode])
        }
        crate::dlss::DLSS if cas => leonida_core::i18n::text("status.sharpen_cas").to_owned(),
        crate::dlss::DLSS => leonida_core::i18n::text("status.sharpen_nis").to_owned(),
        crate::dlss::FSR => leonida_core::i18n::text("status.sharpen_fsr").to_owned(),
        crate::dlss::XESS => {
            let by = if cas { "AMD CAS" } else { "NVIDIA Image Scaling" };
            leonida_core::i18n::format("status.sharpen_xess", &[&by])
        }
        _ => leonida_core::i18n::text("status.sharpen_title_unsupported").to_owned(),
    }
}

/// The report's line (diagnostics builds), once DLSS has evaluated.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if LAST_DLSS.load(Relaxed) == 0 {
        return;
    }
    tracing::debug!(
        "  sharpening ({:?} on DLSS's picture, isolated guard {}) per frame: {:.2} passes; strength {:.2}; since the \
         start {} copies of the output made{}",
        sharpener(),
        guard(),
        PASSES.swap(0, Relaxed) as f64 / frames,
        strength(),
        MADE.load(Relaxed),
        GIVEN_UP.get().map_or(String::new(), |why| format!("; given up: {why}")),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_reads_nis_by_default_and_cas_when_asked() {
        assert_eq!(parse_sharpener(None), (Sharpener::Nis, None));
        assert_eq!(parse_sharpener(Some(" ")).0, Sharpener::Nis);
        assert_eq!(parse_sharpener(Some("nis")), (Sharpener::Nis, None));
        assert_eq!(parse_sharpener(Some(" CAS ")), (Sharpener::Cas, None));
        let (mode, warning) = parse_sharpener(Some("fsr"));
        assert_eq!(mode, Sharpener::Nis);
        assert!(warning.is_some_and(|w| w.contains("fsr")));
    }

    #[test]
    fn the_guard_is_off_unless_asked() {
        for off in [None, Some(""), Some("0"), Some("off"), Some("no"), Some("2")] {
            assert!(!parse_guard(off), "{off:?}");
        }
        for on in ["1", " on ", "TRUE", "yes"] {
            assert!(parse_guard(Some(on)), "{on}");
        }
    }

    #[test]
    fn a_pixel_is_isolated_only_above_the_floor_and_the_ratio() {
        assert!(isolated(8.0, 1.0));
        assert!(isolated(2.1, 1.0));
        assert!(!isolated(2.0, 1.0), "exactly the ratio is kept");
        assert!(!isolated(1.5, 1.0));
        assert!(!isolated(GUARD_FLOOR, 0.0), "at the floor");
        assert!(isolated(GUARD_FLOOR * 1.01, 0.0));
        assert!(isolated(0.5, -3.0), "a negative neighbour counts as black");
        assert!(!isolated(f32::NAN, 0.0));
    }

    #[test]
    fn the_cas_weight_goes_from_an_eighth_to_a_fifth() {
        assert_eq!(cas_peak(0.0), 0.0, "off is nothing");
        assert_eq!(cas_peak(1.0), -1.0 / 5.0);
        assert_eq!(cas_peak(7.0), -1.0 / 5.0);
        assert!(cas_peak(0.5) < cas_peak(0.1));
    }

    fn variants() -> impl Iterator<Item = Variant> {
        (0..VARIANTS).map(|i| Variant {
            hdr: i & 1 != 0,
            guard: i & 2 != 0,
            sharpener: if i & 4 != 0 { Sharpener::Cas } else { Sharpener::Nis },
        })
    }

    #[test]
    fn each_variant_has_its_own_pipeline() {
        let mut seen = [false; VARIANTS];
        for v in variants() {
            assert!(!std::mem::replace(&mut seen[v.index()], true), "{v:?}");
        }
    }

    #[test]
    fn without_the_guard_nis_is_the_source_it_was() {
        for hdr in [false, true] {
            let v = Variant { sharpener: Sharpener::Nis, hdr, guard: false };
            assert_eq!(v.source().expect("the source"), source(hdr));
            let guarded = Variant { guard: true, ..v }.source().expect("the guarded source");
            assert!(guarded.contains("LeonidaGuard(p, (dirUSM.x"));
            assert!(guarded.contains("#define LEONIDA_GUARD_RATIO 2.0\n"));
            assert!(guarded.contains("#define LEONIDA_GUARD_FLOOR 0.015625\n"));
        }
    }

    /// Half of 0.1 is half of what 0.1 adds, in both filters; 0.1 and more are as they were.
    #[test]
    fn a_strength_under_a_tenth_is_that_much_of_a_tenth() {
        for hdr in [false, true] {
            let of = |s| {
                let c = config(s, 64, 32, hdr);
                [c.sharp_strength_min, c.sharp_strength_scale, c.sharp_limit_min, c.sharp_limit_scale]
            };
            let tenth = of(0.1);
            for (half, whole) in of(0.05).into_iter().zip(tenth) {
                assert!((half - whole / 2.0).abs() < 1e-6, "{hdr}: {half} {whole}");
            }
            assert_eq!(of(0.0), [0.0; 4]);
            // NVIDIA's own figures at 0.1, a tenth of the way up its scale.
            let (most, limit) = if hdr { (2.2 - 0.4 * 1.75 * 1.8, 0.6 - 0.4 * 0.6) } else { (1.6 - 0.4 * 1.75 * 1.8, 0.5 - 0.4 * 0.6) };
            assert!((tenth[0] + tenth[1] - most).abs() < 1e-5 && (tenth[2] + tenth[3] - limit).abs() < 1e-5, "{hdr}: {tenth:?}");
        }
        assert!((cas_peak(0.05) - cas_peak(0.1) / 2.0).abs() < 1e-6);
        assert_eq!(cas_peak(0.1), -1.0 / 7.7);
    }

    #[test]
    fn the_constants_are_nis_config_or_cas_peak_and_size() {
        let nis = Variant { sharpener: Sharpener::Nis, hdr: false, guard: false }.constants(0.3, 64, 32);
        assert_eq!(f32::from_bits(nis[0]), 2.0 * 1127.0 / 1024.0);
        assert_eq!(&nis[18..22], &[0, 0, 64, 32], "the input viewport");
        let cas = Variant { sharpener: Sharpener::Cas, hdr: true, guard: true }.constants(0.3, 64, 32);
        assert_eq!(f32::from_bits(cas[0]), cas_peak(0.3));
        assert_eq!(&cas[1..4], &[64, 32, 0]);
    }

    #[cfg(windows)]
    #[test]
    fn every_variant_compiles() {
        use windows::core::s;
        for v in variants() {
            let source = v.source().expect("the source");
            crate::host::compile(&source, s!("main"), s!("cs_5_1")).unwrap_or_else(|e| panic!("{v:?}: {e}"));
        }
    }

    /// CAS as the shader runs it, for one pixel of a `width`-wide picture.
    fn cas_reference(picture: &[[f32; 4]], width: usize, height: usize, x: usize, y: usize, peak: f32, hdr: bool) -> [f32; 3] {
        let tone = |c: [f32; 4]| -> [f32; 3] {
            if hdr {
                let c = [c[0].max(0.0), c[1].max(0.0), c[2].max(0.0)];
                let m = 1.0 + c[0].max(c[1]).max(c[2]);
                [c[0] / m, c[1] / m, c[2] / m]
            } else {
                [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]
            }
        };
        let mut t = [[0.0f32; 3]; 9];
        for (k, t) in t.iter_mut().enumerate() {
            let qx = (x as i64 + k as i64 % 3 - 1).clamp(0, width as i64 - 1) as usize;
            let qy = (y as i64 + k as i64 / 3 - 1).clamp(0, height as i64 - 1) as usize;
            *t = tone(picture[qy * width + qx]);
        }
        let mut o = [0.0f32; 3];
        for ch in 0..3 {
            let cross = [t[1][ch], t[3][ch], t[4][ch], t[5][ch], t[7][ch]];
            let corners = [t[0][ch], t[2][ch], t[6][ch], t[8][ch]];
            let mn_c = cross.iter().copied().fold(f32::MAX, f32::min);
            let mx_c = cross.iter().copied().fold(f32::MIN, f32::max);
            let mn = mn_c + corners.iter().copied().fold(mn_c, f32::min);
            let mx = mx_c + corners.iter().copied().fold(mx_c, f32::max);
            let amp = (mn.min(2.0 - mx) / mx.max(1.0e-6)).clamp(0.0, 1.0).sqrt();
            let w = amp * peak;
            o[ch] = ((w * (t[1][ch] + t[3][ch] + t[5][ch] + t[7][ch]) + t[4][ch]) / (1.0 + 4.0 * w)).clamp(0.0, 1.0);
        }
        if hdr {
            let d = (1.0 - o[0].max(o[1]).max(o[2])).max(1.0 / 65504.0);
            o = [o[0] / d, o[1] / d, o[2] / d];
        }
        o
    }

    const SIZE: usize = 64;

    /// A picture with edges, a gradient, noise and lone bright pixels (at
    /// the returned places), up to `top`; and two bright pixels on its
    /// edge, which are not isolated (the edge repeats them as their own
    /// neighbours).
    fn picture(top: f32) -> (Vec<[f32; 4]>, Vec<(usize, usize)>) {
        let mut seed = 0x2545_f491_u32;
        let mut noise = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 1000) as f32 / 1000.0
        };
        let mut out = Vec::with_capacity(SIZE * SIZE);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let base = if (x / 8 + y / 8) % 2 == 0 { 0.2 } else { 0.5 };
                let g = x as f32 / SIZE as f32 * 0.3;
                let n = noise() * 0.05;
                out.push([(base + g + n) * top, (base + n) * top, (base + 0.5 * g) * top, 1.0]);
            }
        }
        let lone = vec![(10, 20), (40, 33), (31, 32)];
        for &(x, y) in lone.iter().chain(&[(0, 5), (63, 63)]) {
            out[y * SIZE + x] = [8.0 * top, 7.0 * top, 6.0 * top, 0.5];
        }
        (out, lone)
    }

    /// Runs a variant's `pipeline`, made by `pass`, at `strength` on `input`
    /// (SIZE x SIZE, RGBA32F) on `device` and reads the result back.
    unsafe fn sharpen_on(
        device: &ID3D12Device,
        (variant, pass, pipeline): &(Variant, Pass, ID3D12PipelineState),
        strength: f32,
        input: &[[f32; 4]],
    ) -> Vec<[f32; 4]> {
        use crate::cardwrite::tests::run;
        let pitch = (SIZE * 16) as u32;
        let bytes = (pitch as usize * SIZE) as u64;
        let format = DXGI_FORMAT_R32G32B32A32_FLOAT;
        let texture = |flags, state| {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: SIZE as u64,
                Height: SIZE as u32,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: flags,
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            // SAFETY: plain creation.
            unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }
                .expect("a texture");
            made.expect("the texture")
        };
        let buffer = |kind, state| {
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
            let mut made: Option<ID3D12Resource> = None;
            let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
            // SAFETY: plain creation.
            unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }
                .expect("a buffer");
            made.expect("the buffer")
        };
        let source = texture(D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        let target = texture(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        let upload = buffer(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        let readback = buffer(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        let footprint = |buffer: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                        Format: format,
                        Width: SIZE as u32,
                        Height: SIZE as u32,
                        Depth: 1,
                        RowPitch: pitch,
                    },
                },
            },
        };
        let subresource = |texture: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let constants = variant.constants(strength, SIZE as u32, SIZE as u32);
        // SAFETY: live objects made here, the list waited for before they
        // are dropped; the buffers are mapped outside the list's run.
        unsafe {
            let mut data = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut data)).expect("the upload buffer mapped");
            std::ptr::copy_nonoverlapping(input.as_ptr().cast::<u8>(), data.cast::<u8>(), bytes as usize);
            upload.Unmap(0, None);
            device.CreateShaderResourceView(&source, None, D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu });
            device.CreateUnorderedAccessView(
                &target,
                None::<&ID3D12Resource>,
                None,
                D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + pass.step as usize },
            );
            run(device, &|list| {
                list.CopyTextureRegion(&subresource(&source), 0, 0, 0, &footprint(&upload), None);
                list.ResourceBarrier(&[crate::host::transition(
                    &source,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                )]);
                list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
                list.SetComputeRootSignature(&pass.root);
                list.SetPipelineState(pipeline);
                list.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
                list.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu });
                list.Dispatch((SIZE as u32).div_ceil(variant.block()), (SIZE as u32).div_ceil(variant.block()), 1);
                list.ResourceBarrier(&[crate::host::transition(
                    &target,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                )]);
                list.CopyTextureRegion(&footprint(&readback), 0, 0, 0, &subresource(&target), None);
            });
            let mut data = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut data)).expect("the readback buffer mapped");
            std::slice::from_raw_parts(data.cast::<[f32; 4]>(), SIZE * SIZE).to_vec()
        }
    }

    /// On each device there is: the guard changes no pixel but the lone
    /// bright ones, which it leaves as they were read (NIS and CAS, SDR
    /// and linear HDR); CAS gives what [`cas_reference`] gives.
    #[cfg(windows)]
    #[test]
    fn the_guard_changes_only_lone_bright_pixels_and_cas_is_cas() {
        use std::time::{Duration, Instant};
        let _one = crate::cardwrite::tests::one_device_test();
        // SAFETY: devices made for the test.
        let devices = unsafe { crate::cardwrite::tests::devices() };
        for (backend, _, device) in &devices {
            for (sharpener, hdr) in [(Sharpener::Nis, false), (Sharpener::Nis, true), (Sharpener::Cas, false), (Sharpener::Cas, true)] {
                let top = if hdr { 4.0 } else { 0.12 };
                let (input, lone) = picture(top);
                let off = Variant { sharpener, hdr, guard: false };
                let on = Variant { guard: true, ..off };
                let made = [off, on].map(|variant| {
                    let pass = Pass::new(device).expect("the heap and root signature");
                    let pipeline = pass.make(device, variant).expect("the pipeline");
                    (variant, pass, pipeline)
                });
                // One pipeline may give two pictures: on an RTX 3090 one the
                // first few times and another, for good, within a quarter of
                // a second (a driver may compile a program again in the
                // background). CAS's two differ by up to 3 units in the last
                // place in SDR and by more in HDR; with the guard and without
                // they are the same two. So both run until they agree to the
                // bit five times in a row: never if the guard changes a pixel
                // more. A fault that comes only now and then may still get
                // through.
                const IN_A_ROW: u32 = 5;
                let mut agreed = 0;
                let began = Instant::now();
                let [plain, guarded] = loop {
                    // SAFETY: a live device.
                    let both = made.each_ref().map(|m| unsafe { sharpen_on(device, m, 0.5, &input) });
                    let agree = both[0].iter().zip(&both[1]).enumerate().all(|(i, (p, g))| {
                        lone.contains(&(i % SIZE, i / SIZE)) || p.map(f32::to_bits) == g.map(f32::to_bits)
                    });
                    agreed = if agree { agreed + 1 } else { 0 };
                    if agreed == IN_A_ROW || began.elapsed() > Duration::from_secs(20) {
                        break both;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                };
                let what = format!("{backend}, {sharpener:?}, HDR {hdr}");
                let mut changed = 0;
                for (i, (p, g)) in plain.iter().zip(&guarded).enumerate() {
                    let (x, y) = (i % SIZE, i / SIZE);
                    if lone.contains(&(x, y)) {
                        if sharpener == Sharpener::Cas {
                            assert_eq!(*g, input[i], "{what}: lone pixel ({x}, {y}) written as read");
                        } else {
                            // NIS's sharpening set to 0: its own bilinear
                            // tap at the centre, clamped in SDR.
                            let want = if hdr { input[i] } else { input[i].map(|v| v.clamp(0.0, 1.0)) };
                            for ch in 0..3 {
                                assert!((g[ch] - want[ch]).abs() <= 1e-5 * want[ch].abs().max(1.0), "{what}: ({x}, {y}) {g:?} {want:?}");
                            }
                        }
                        if p != g {
                            changed += 1;
                        }
                    } else {
                        assert_eq!(p.map(f32::to_bits), g.map(f32::to_bits), "{what}: ({x}, {y}) changed by the guard");
                    }
                }
                assert_eq!(agreed, IN_A_ROW, "{what}: how often in a row both agreed at the end of 20 seconds");
                assert!(changed > 0, "{what}: the lone pixels were sharpened without the guard too");
                if sharpener == Sharpener::Cas {
                    for (i, p) in plain.iter().enumerate() {
                        let (x, y) = (i % SIZE, i / SIZE);
                        let want = cas_reference(&input, SIZE, SIZE, x, y, cas_peak(0.5), hdr);
                        for ch in 0..3 {
                            let tolerance = 2e-4 * want[ch].abs().max(1.0) * if hdr { 50.0 } else { 1.0 };
                            assert!((p[ch] - want[ch]).abs() <= tolerance, "{what}: ({x}, {y}) {p:?} {want:?}");
                        }
                        assert_eq!(p[3], input[i][3], "{what}: alpha");
                    }
                }
            }
        }
    }
}
