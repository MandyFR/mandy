//! Rare over-bright samples ("spikes") of the colour the title hands DLSS,
//! bounded by the pixel's own past: the `reflection_sparkles` option of F1,
//! live, and `LEONIDA_UPSCALER_SPIKE_CLAMP`, which goes ahead of it. Off by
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
//! The same history bounds the other way too, on its own switch
//! (`LEONIDA_UPSCALER_SPIKE_CLAMP_LOW`, off by default): the dark points
//! still seen under the reflection, which the bound above leaves on purpose.
//! A pixel darker than the darkest of the 3x3 history over `k_low` is raised
//! to that, with the same guards. Each bound is on or off by itself; the
//! pass runs where either is, compiled with only those that are on.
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
//!    with the low bound on, likewise a pixel darker than the darkest
//!    history of the 3x3 over `k_low` is brought up to that, the light it
//!    lacks added in the hue of its 8 neighbours, unless these are all
//!    under it too (a shadow that comes), it was raised
//!    the [`RELEASE`] frames before, or it is under [`DARKEST_RAISED`] of the
//!    bound (black: its hue is noise, left as it is). The frames in a row
//!    count one way: a run the other way starts again from 0;
//! 4. the history is the bounded luminance (divided by the pre-exposure)
//!    blended with the history at the reprojected place, `alpha` its weight.
//!
//! The two guards of step 3 are not in the offline simulation: without them a
//! light that comes on (a flash, a lamp switched on, a dark history) could
//! only ever grow by 1 % a frame, or never from black.
//!
//! The history is two textures (luminance, depth, the frames bounded in a
//! row and which way, packed in one word: [`pack`]) used in turn, made for
//! the largest render size seen and read and written as unordered views, so
//! that a pass transitions none of them; it starts again on the title's reset, a
//! change of the render size, and a gap of more than [`GAP`] between two
//! passes. The pass runs over the render size only (DLSS reads nothing of
//! the colour outside it), its views are written only for objects no table
//! of our heap shows yet ([`table`]), and its pixels brought down and
//! raised are counted apart, one add a group of 8x8 and a way, read back one
//! pass in [`COPY_EVERY`]; the shares a minute go to the log, with
//! `LEONIDA_CARD_TIMES` the card's time of the pass too (`crate::cardzones::tracked`).
//!
//! Off, nothing is made and nothing recorded: DLSS gets the colour as
//! before. Not part of any translation's key. Motion vectors at the output's
//! size (`FFX_DISPLAY_RESOLUTION_MV`) are not handled: the pass is then not
//! recorded (said once). A failure is said once and gives the pass up for the
//! run.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use windows::core::Interface;

use crate::host::HostList;

const SWITCH: &str = "LEONIDA_UPSCALER_SPIKE_CLAMP";
const SWITCH_LOW: &str = "LEONIDA_UPSCALER_SPIKE_CLAMP_LOW";
/// The ratio over the brightest history around, when the switch gives none.
pub(crate) const DEFAULT_K: f32 = 1.25;
/// The ratio under the darkest history around, when the low switch gives none.
pub(crate) const DEFAULT_K_LOW: f32 = 1.25;
/// The history's weight in its blend, when the switch gives none.
pub(crate) const DEFAULT_ALPHA: f32 = 0.9;
/// How far (relative, in the depth's reciprocal) the history's depth may be
/// from the pixel's and still be the same surface.
pub(crate) const DEPTH_TOLERANCE: f32 = 0.1;
/// A pixel bounded this many frames in a row (the same way) passes as it is.
pub(crate) const RELEASE: u32 = 4;
/// A pixel under the low bound is raised only when its luminance is above
/// this share of the bound: darker, its colour is (next to) black and its
/// hue mere noise, scaled by more than a thousand; it is left as it is.
pub(crate) const DARKEST_RAISED: f32 = 1e-3;
/// A gap between two passes after which the history starts again.
const GAP: Duration = Duration::from_millis(250);

/// What `LEONIDA_UPSCALER_SPIKE_CLAMP` asks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    pub(crate) k: f32,
    pub(crate) alpha: f32,
}

/// The two bounds as asked: `high` the ratio over the brightest history
/// around (`LEONIDA_UPSCALER_SPIKE_CLAMP`), `low` the ratio under the darkest
/// (`LEONIDA_UPSCALER_SPIKE_CLAMP_LOW`), each on or off by itself; `alpha`
/// the history's weight (the high switch's, else the default).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Clamps {
    pub(crate) high: Option<f32>,
    pub(crate) low: Option<f32>,
    pub(crate) alpha: f32,
}

/// The pass's bounds from the two switches: None where both are off.
pub(crate) fn clamps(high: Option<Settings>, low: Option<f32>) -> Option<Clamps> {
    if high.is_none() && low.is_none() {
        return None;
    }
    Some(Clamps { high: high.map(|s| s.k), low, alpha: high.map_or(DEFAULT_ALPHA, |s| s.alpha) })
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

/// `LEONIDA_UPSCALER_SPIKE_CLAMP_LOW`: unset, empty or an off word: off; an
/// on word (`1` among them): on with [`DEFAULT_K_LOW`]; a number of 1 or
/// more: on with that ratio. Anything else is read as on with the default,
/// with a warning.
pub(crate) fn parse_low(value: Option<&str>) -> (Option<f32>, Option<String>) {
    let Some(raw) = value else { return (None, None) };
    let said = raw.trim();
    match said.to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" | "no" => return (None, None),
        "1" | "on" | "true" | "yes" => return (Some(DEFAULT_K_LOW), None),
        _ => {}
    }
    match said.parse::<f32>() {
        Ok(k) if k.is_finite() && k >= 1.0 => (Some(k), None),
        _ => (
            Some(DEFAULT_K_LOW),
            Some(format!("{said:?} is not a ratio of 1 or more; read as on with k {DEFAULT_K_LOW}")),
        ),
    }
}

/// What the player asks of the high bound in the menu: [`UNASKED`], off or on.
static ASKED: AtomicU8 = AtomicU8::new(UNASKED);
const UNASKED: u8 = 2;

/// The `reflection_sparkles` option, live: `None` at its default. The variable
/// goes ahead of it.
pub fn ask(on: Option<bool>) {
    ASKED.store(on.map_or(UNASKED, u8::from), Relaxed);
}

/// Whether the option's default is on, on this PC and as the others stand.
pub fn by_default() -> bool {
    false
}

/// Whether a value of `LEONIDA_UPSCALER_SPIKE_CLAMP` turns the bound on; none
/// where it says nothing.
pub fn variable(value: &str) -> Option<bool> {
    (!value.trim().is_empty()).then(|| parse(Some(value)).0.is_some())
}

/// The bounds now: the variables', and where the high one's says nothing the
/// option's, or its default. None where both are off.
pub(crate) fn settings() -> Option<Clamps> {
    let (said, given) = *read();
    if said {
        return given;
    }
    let on = match ASKED.load(Relaxed) {
        UNASKED => by_default(),
        on => on != 0,
    };
    with_option(given, on)
}

/// [`settings`], for each dispatch: a pass whose bounds were turned off gives
/// back what it holds.
pub(crate) fn now() -> Option<Clamps> {
    let clamps = settings();
    hand_over(clamps);
    clamps
}

/// `given`, the low bound alone or nothing, with the high one the option turns on.
fn with_option(given: Option<Clamps>, on: bool) -> Option<Clamps> {
    let high = on.then_some(Settings { k: DEFAULT_K, alpha: DEFAULT_ALPHA });
    clamps(high, given.and_then(|c| c.low))
}

/// The two variables, read once, their lines said then: whether the high
/// bound's says anything, and what they give.
fn read() -> &'static (bool, Option<Clamps>) {
    static READ: OnceLock<(bool, Option<Clamps>)> = OnceLock::new();
    READ.get_or_init(|| {
        let said = std::env::var(SWITCH).is_ok_and(|v| !v.trim().is_empty());
        let (high, warning) = parse(std::env::var(SWITCH).ok().as_deref());
        if let Some(w) = warning {
            tracing::warn!("{SWITCH}: {w}");
        }
        let (low, warning) = parse_low(std::env::var(SWITCH_LOW).ok().as_deref());
        if let Some(w) = warning {
            tracing::warn!("{SWITCH_LOW}: {w}");
        }
        match high {
            Some(s) => tracing::info!(
                k = s.k,
                alpha = s.alpha,
                "upscaler spike clamp: on; a pixel brighter than k times the brightest of its reprojected history \
                 is brought down to it before DLSS ({SWITCH})"
            ),
            None => tracing::debug!("upscaler spike clamp: off ({SWITCH})"),
        }
        match low {
            Some(k) => tracing::info!(
                k_low = k,
                alpha = high.map_or(DEFAULT_ALPHA, |s| s.alpha),
                "upscaler spike clamp (low): on; a pixel darker than the darkest of its reprojected history over \
                 k_low is brought up to it before DLSS ({SWITCH_LOW})"
            ),
            None => tracing::debug!("upscaler spike clamp (low): off ({SWITCH_LOW})"),
        }
        (said, clamps(high, low))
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
    /// Brought down to the high bound.
    Bounded,
    /// Brought up to the low bound.
    Raised,
    /// Beyond a bound, but its neighbours are all beyond it too.
    LightChanged,
    /// Beyond a bound, but bounded that way the [`RELEASE`] frames before.
    Released,
}

/// The frames a pixel was bounded in a row, and which way (`low`: raised).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Streak {
    pub(crate) frames: u32,
    pub(crate) low: bool,
}

/// The rule the shader runs for a pixel whose history is there: `colour`
/// (already divided by the pre-exposure), its 8 neighbours
/// (likewise), the 3x3 history around the reprojected place, the history
/// there, the frames it was bounded in a row before (and which way). Gives
/// the colour, the history to keep, the frames bounded in a row now and what
/// was done. A run the other way starts again at 0: a pixel bounded down
/// then up is noise, not a light that stays. Written again here, for the
/// tests.
#[cfg(test)]
pub(crate) fn bound(
    colour: [f32; 3],
    neighbours: [[f32; 3]; 8],
    history_around: [f32; 9],
    history_here: f32,
    was: Streak,
    c: Clamps,
) -> ([f32; 3], f32, Streak, Outcome) {
    let l = luma(colour);
    let blend = |l: f32| c.alpha * history_here + (1.0 - c.alpha) * l;
    let scaled = |f: f32| [colour[0] * f, colour[1] * f, colour[2] * f];
    let none = Streak::default();
    if let Some(k) = c.high {
        let most = history_around.iter().fold(0.0f32, |m, &h| m.max(h));
        let bound = k * most;
        if l > bound {
            let run = if was.low { 0 } else { was.frames };
            if neighbours.iter().all(|&n| luma(n) > bound) {
                return (colour, blend(l), none, Outcome::LightChanged);
            }
            if run >= RELEASE {
                return (colour, blend(l), none, Outcome::Released);
            }
            return (scaled(bound / l), blend(bound), Streak { frames: run + 1, low: false }, Outcome::Bounded);
        }
    }
    if let Some(k_low) = c.low {
        let least = history_around.iter().fold(f32::INFINITY, |m, &h| m.min(h));
        let floor = least / k_low;
        if l < floor && l > floor * DARKEST_RAISED {
            let run = if was.low { was.frames } else { 0 };
            if neighbours.iter().all(|&n| luma(n) < floor) {
                return (colour, blend(l), none, Outcome::LightChanged);
            }
            if run >= RELEASE {
                return (colour, blend(l), none, Outcome::Released);
            }
            // Not scaled: a point the headlights miss holds the sky's light
            // alone, and scaling that gives a blue point on a warm road.
            let light = neighbours.iter().fold([0.0f32; 3], |s, n| std::array::from_fn(|i| s[i] + n[i].max(0.0)));
            let lacks = (floor - l) / luma(light);
            let raised = std::array::from_fn(|i| colour[i] + light[i] * lacks);
            return (raised, blend(floor), Streak { frames: run + 1, low: true }, Outcome::Raised);
        }
    }
    (colour, blend(l), none, Outcome::Kept)
}

/// Whether the history's depth `before` is the pixel's `now`, both as
/// reciprocal depths (1 near, 0 far).
#[cfg(test)]
pub(crate) fn same_surface(now: f32, before: f32) -> bool {
    (now - before).abs() <= DEPTH_TOLERANCE * now.max(before)
}

/// The history's texel of a pixel, one 32-bit word ([`HISTORY`]): the
/// luminance's half float without its sign (it is never below 0) in bits
/// 0-14, the frames bounded in a row (0 to [`RELEASE`]) in bit 15 (its lowest
/// bit) and bits 30-31, which way they were bounded (1: raised by the low
/// bound) in bit 16, and the reciprocal depth's half float, held in 0-1 so
/// that its sign and top exponent bit are 0, without its lowest mantissa bit
/// (2^-10 of the depth, against a tolerance of a tenth), in bits 17-29.
#[cfg(test)]
pub(crate) fn pack(luma_half: u16, depth_half: u16, streak: Streak) -> u32 {
    u32::from(luma_half & 0x7fff)
        | ((streak.frames & 1) << 15)
        | (u32::from(streak.low) << 16)
        | (u32::from((depth_half & 0x3ffe) >> 1) << 17)
        | ((streak.frames >> 1) << 30)
}

/// [`pack`] read back: the luminance's and the depth's half floats (the
/// depth's lowest bit 0), the frames bounded in a row and which way.
#[cfg(test)]
pub(crate) fn unpack(texel: u32) -> (u16, u16, Streak) {
    (
        (texel & 0x7fff) as u16,
        (((texel >> 17) & 0x1fff) << 1) as u16,
        Streak { frames: ((texel >> 15) & 1) | ((texel >> 30) << 1), low: (texel >> 16) & 1 != 0 },
    )
}

/// The pass, mirroring [`bound`], [`same_surface`] and [`pack`]. `t0` the
/// colour, `t1` its depth, `t2` the motion vectors; `u0` ours, `u1` the
/// history before, `u2` the history after (both histories rest as unordered
/// views), `u3` the counts of pixels bounded down (bytes 0-3) and raised
/// (4-7). Run over the render size only: DLSS reads no texel of the colour
/// outside it. Compiled with `CLAMP_HIGH` and `CLAMP_LOW` defined to 0 or 1
/// ([`shader`]): a bound that is off costs no instruction and no read.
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
    float inv_k_low;
    float darkest;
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

groupshared uint group_changed[2];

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
    return f16tof32(((h >> 17) & 0x1fffu) << 1);
}

uint history_streak(uint h) {
    return ((h >> 15) & 1u) | ((h >> 30) << 1);
}

bool history_low(uint h) {
    return ((h >> 16) & 1u) != 0u;
}

// `rzh` the depth's half float, its lowest bit already 0.
uint history_pack(float l, uint rzh, uint streak, bool low) {
    return (f32tof16(l) & 0x7fffu) | ((streak & 1u) << 15) | ((low ? 1u : 0u) << 16) | ((rzh & 0x3ffeu) << 16)
        | ((streak >> 1) << 30);
}

// Whether the 8 neighbours of `p` are all beyond `b`: above it, or under it.
// `light` their colours' sum, for its hue.
bool all_beyond(int2 p, int2 last, float b, bool above, out float3 light) {
    bool all_b = true;
    light = 0.0;
    [unroll] for (int ny = -1; ny <= 1; ny++) {
        [unroll] for (int nx = -1; nx <= 1; nx++) {
            if (nx == 0 && ny == 0) {
                continue;
            }
            int2 r = clamp(p + int2(nx, ny), int2(0, 0), last);
            float4 n = colour.Load(int3(r, 0));
            n = finite4(n) ? n : 0.0;
            float nl = luma(n) * inv_pre;
            light += max(n.rgb, 0.0);
            all_b = all_b && (above ? nl > b : nl < b);
        }
    }
    return all_b;
}

// The pixel at `p` (inside the render size): its colour bounded into ours,
// its history after; 0, or 1 where it was brought down, 2 where raised.
uint spike(int2 p) {
    float4 c = colour.Load(int3(p, 0));
    int2 last = int2(render) - 1;
    float d = depth.Load(int3(p, 0)).x;
    float rz = (flags & F_DEPTH_INVERTED) != 0u ? d : 1.0 - d;
    // Held in 0-1, where a depth is: the packing's room; compared as kept.
    uint rzh = f32tof16(min(max(rz, 0.0), 1.0)) & 0x3ffeu;
    rz = f16tof32(rzh);
    bool sound = finite4(c);
    float l = sound ? luma(c) * inv_pre : 0.0;
    float4 o = c;
    uint did = 0u;
    bool has_history = false;
    float here = 0.0;
    uint streak = 0u;
    bool low = false;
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
                uint was = history_streak(h);
                bool was_low = history_low(h);
                float most = 0.0;
                float least = 65504.0;
                [unroll] for (int dy = -1; dy <= 1; dy++) {
                    [unroll] for (int dx = -1; dx <= 1; dx++) {
                        int2 r = clamp(q + int2(dx, dy), int2(0, 0), last);
                        float hl = history_luma(before[r]);
#if CLAMP_HIGH
                        most = max(most, hl);
#endif
#if CLAMP_LOW
                        least = min(least, hl);
#endif
                    }
                }
#if CLAMP_HIGH
                float bound = k * most;
                if (l > bound) {
                    uint run = was_low ? 0u : was;
                    float3 light;
                    if (run < release && !all_beyond(p, last, bound, true, light)) {
                        o = float4(c.rgb * (bound / l), c.a);
                        l = bound;
                        did = 1u;
                        streak = run + 1u;
                    }
                }
#endif
#if CLAMP_LOW
                // Exclusive of the high bound: least / k_low <= most <= k * most.
                float floor_ = least * inv_k_low;
                if (l < floor_ && l > floor_ * darkest) {
                    uint run = was_low ? was : 0u;
                    float3 light;
                    if (run < release && !all_beyond(p, last, floor_, false, light)) {
                        // Not all under the floor, which is over 0: `light` has some.
                        o = float4(c.rgb + light * ((floor_ - l) / (luma(float4(light, 0.0)) * inv_pre)), c.a);
                        l = floor_;
                        did = 2u;
                        streak = run + 1u;
                        low = true;
                    }
                }
#endif
            }
        }
    }
    bounded[p] = o;
    float kept = has_history ? alpha * here + (1.0 - alpha) * l : l;
    // Held inside half floats: an infinite history would never bound again.
    after[p] = history_pack(min(kept, 65000.0), rzh, streak, low);
    return did;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID, uint gi : SV_GroupIndex) {
    if (gi < 2u) {
        group_changed[gi] = 0u;
    }
    GroupMemoryBarrierWithGroupSync();
    // Not `?:`, which runs both sides.
    if (all(id.xy < render)) {
        uint did = spike(int2(id.xy));
        if (did != 0u) {
            InterlockedAdd(group_changed[did - 1u], 1u);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    // One add a group and a way, not one a pixel bounded.
    if (gi < 2u && group_changed[gi] != 0u) {
        changed.InterlockedAdd(gi * 4u, group_changed[gi]);
    }
}
";

/// [`SHADER`] with the bounds that are on.
pub(crate) fn shader(high: bool, low: bool) -> String {
    format!("#define CLAMP_HIGH {}\n#define CLAMP_LOW {}\n{SHADER}", u8::from(high), u8::from(low))
}

/// The constants' 32-bit values.
const CONSTANTS: u32 = 12;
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
static REPORTED: Mutex<Option<(Instant, [u32; 2])>> = Mutex::new(None);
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

impl Kept {
    /// Lets go of the textures and of what the tables show; when each table was
    /// last used stays, for a list that still reads its views.
    fn let_go(&mut self) {
        self.texture = None;
        self.history = None;
        self.made = [0, 0];
        self.valid = false;
        for table in &mut self.tables {
            table.shows = None;
        }
    }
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

/// The passes made: one for each of the two bounds on or off, as their shader
/// is compiled with those that are on alone.
static MADE: [OnceLock<Option<Pass>>; 4] = [const { OnceLock::new() }; 4];

/// The place in [`MADE`] of the pass with these bounds.
fn place(clamps: Clamps) -> usize {
    usize::from(clamps.high.is_some()) | usize::from(clamps.low.is_some()) << 1
}

fn pass(device: &ID3D12Device, clamps: Clamps) -> Option<&'static Pass> {
    let made = || Pass::new(device, clamps).map_err(|e| give_up(format!("its objects ({e})"))).ok();
    MADE[place(clamps)].get_or_init(made).as_ref()
}

/// The place of the pass that holds textures; [`NONE_HOLDS`]: none does.
static HOLDS: AtomicU8 = AtomicU8::new(NONE_HOLDS);
const NONE_HOLDS: u8 = u8::MAX;

/// The bounds now are `clamps`: a pass with others gives its textures back (the
/// player turned the option off, or on). What a list still reads that list
/// holds. Nothing to do costs a load.
fn hand_over(clamps: Option<Clamps>) {
    let now = clamps.map_or(NONE_HOLDS, |c| place(c) as u8);
    if HOLDS.load(Relaxed) == now {
        return;
    }
    let before = HOLDS.swap(now, Relaxed);
    let Some(Some(pass)) = MADE.get(usize::from(before)).and_then(OnceLock::get) else { return };
    let mut kept = pass.kept.lock().unwrap_or_else(|e| e.into_inner());
    kept.let_go();
    drop(kept);
    tracing::info!("upscaler spike clamp: its textures given back, the bounds asked for changed");
}

impl Pass {
    fn new(device: &ID3D12Device, clamps: Clamps) -> windows::core::Result<Pass> {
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
        let code = crate::host::compile(&shader(clamps.high.is_some(), clamps.low.is_some()), s!("main"), s!("cs_5_1"))?;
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
            read_back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 8 }), Some(&mut mapped))?;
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

    /// The pixels brought down and raised, as last read back.
    fn seen(&self) -> [u32; 2] {
        // SAFETY: the mapping of 8 aligned bytes kept for the run.
        unsafe { [self.seen.read_volatile(), self.seen.add(1).read_volatile()] }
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
    let clamps = settings()?;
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
    let pass = pass(device, clamps)?;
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
        clamps.high.unwrap_or(DEFAULT_K).to_bits(),
        clamps.alpha.to_bits(),
        (1.0 / inputs.pre_exposure).to_bits(),
        DEPTH_TOLERANCE.to_bits(),
        flags,
        RELEASE,
        (1.0 / clamps.low.unwrap_or(DEFAULT_K_LOW)).to_bits(),
        DARKEST_RAISED.to_bits(),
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
            l.CopyBufferRegion(&pass.read_back, 0, &pass.count, 0, 8);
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
    report(pass.seen(), clamps);
    Some(ours)
}

/// The share of pixels brought down and, in its own line, raised, at INFO,
/// once a minute at most (the counts read back one pass in [`COPY_EVERY`],
/// so up to that many passes late), each for the bound that is on, and with
/// `LEONIDA_CARD_TIMES` the card's time of the pass in another line.
fn report(seen: [u32; 2], clamps: Clamps) {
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
    if clamps.high.is_some() {
        let bounded = seen[0].wrapping_sub(before[0]);
        tracing::info!(
            bounded,
            pixels,
            passes,
            per_mille = format_args!("{:.3}", per_mille(bounded, pixels)),
            seconds = elapsed.as_secs(),
            "upscaler spike clamp: pixels bounded by their history since the last report, of the pixels seen ({SWITCH})"
        );
    }
    if clamps.low.is_some() {
        let raised = seen[1].wrapping_sub(before[1]);
        tracing::info!(
            raised,
            pixels,
            passes,
            per_mille = format_args!("{:.3}", per_mille(raised, pixels)),
            seconds = elapsed.as_secs(),
            "upscaler spike clamp (low): pixels raised to their history's bound since the last report, of the pixels \
             seen ({SWITCH_LOW})"
        );
    }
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
        Clamps, DARKEST_RAISED, DEFAULT_ALPHA, DEFAULT_K, DEFAULT_K_LOW, Outcome, RELEASE, Settings, Streak, clamps,
        luma, pack, parse, parse_low, per_mille, same_surface, shader, unpack,
    };

    const S: Settings = Settings { k: DEFAULT_K, alpha: DEFAULT_ALPHA };
    /// The high bound alone, as before the low one.
    const D: Clamps = Clamps { high: Some(DEFAULT_K), low: None, alpha: DEFAULT_ALPHA };
    /// The low bound alone.
    const L: Clamps = Clamps { high: None, low: Some(DEFAULT_K_LOW), alpha: DEFAULT_ALPHA };
    /// Both.
    const B: Clamps = Clamps { high: Some(DEFAULT_K), low: Some(DEFAULT_K_LOW), alpha: DEFAULT_ALPHA };

    /// [`super::bound`] among grey neighbours of these luminances.
    fn bound(
        colour: [f32; 3],
        neighbours: [f32; 8],
        around: [f32; 9],
        here: f32,
        was: Streak,
        c: Clamps,
    ) -> ([f32; 3], f32, Streak, Outcome) {
        super::bound(colour, neighbours.map(|n| [n; 3]), around, here, was, c)
    }

    const fn up(frames: u32) -> Streak {
        Streak { frames, low: false }
    }

    const fn down(frames: u32) -> Streak {
        Streak { frames, low: true }
    }

    #[test]
    fn the_option_turns_the_high_bound_on_beside_the_low_one() {
        assert_eq!(super::with_option(None, false), None);
        assert_eq!(super::with_option(None, true), Some(D));
        assert_eq!(super::with_option(Some(L), false), Some(L), "the low one is the variable's alone");
        assert_eq!(super::with_option(Some(L), true), Some(B));
        // Each has a shader of its own.
        let places = [D, L, B].map(super::place);
        assert!(places.iter().all(|&at| (1..4).contains(&at)) && places[0] != places[1] && places[1] != places[2] && places[0] != places[2]);
    }

    #[test]
    fn the_variable_says_on_off_or_nothing() {
        use super::variable;
        assert_eq!([variable("1"), variable("1.1"), variable("1.3, 0.8")], [Some(true); 3]);
        assert_eq!([variable("0"), variable("off")], [Some(false); 2]);
        assert_eq!([variable(""), variable("  ")], [None; 2]);
    }

    #[test]
    fn the_switch_reads_off_on_a_ratio_and_a_weight() {
        for off in [None, Some(""), Some("0"), Some(" off "), Some("no")] {
            assert_eq!(parse(off), (None, None), "{off:?}");
        }
        for on in ["1", "on", "TRUE", "yes "] {
            assert_eq!(parse(Some(on)), (Some(S), None), "{on}");
        }
        assert_eq!(parse(Some("1.25")), (Some(Settings { k: 1.25, alpha: DEFAULT_ALPHA }), None));
        assert_eq!(parse(Some("1.0")), (Some(Settings { k: 1.0, alpha: DEFAULT_ALPHA }), None));
        assert_eq!(parse(Some("1.5, 0.8")), (Some(Settings { k: 1.5, alpha: 0.8 }), None));
        assert_eq!(parse(Some("1.1,0")), (Some(Settings { k: 1.1, alpha: 0.0 }), None));
        for bad in ["0.9", "nope", "inf", "NaN", "1.1,1", "1.1,-0.1", "1.1,x", "1.1,0.9,3"] {
            let (s, warning) = parse(Some(bad));
            assert_eq!(s, Some(S), "{bad}");
            assert!(warning.is_some(), "{bad}");
        }
    }

    #[test]
    fn the_low_switch_reads_off_on_and_a_ratio() {
        for off in [None, Some(""), Some("0"), Some(" off "), Some("false")] {
            assert_eq!(parse_low(off), (None, None), "{off:?}");
        }
        for on in ["1", "on", "Yes", " true"] {
            assert_eq!(parse_low(Some(on)), (Some(1.25), None), "{on}");
        }
        assert_eq!(parse_low(Some("1.5")), (Some(1.5), None));
        assert_eq!(parse_low(Some(" 2 ")), (Some(2.0), None));
        assert_eq!(parse_low(Some("1.0")), (Some(1.0), None));
        // No weight here: the history's weight is the high switch's.
        for bad in ["0.5", "inf", "NaN", "x", "1.25,0.8", "-1"] {
            let (k, warning) = parse_low(Some(bad));
            assert_eq!(k, Some(DEFAULT_K_LOW), "{bad}");
            assert!(warning.is_some(), "{bad}");
        }
    }

    #[test]
    fn the_two_bounds_are_switched_apart() {
        assert_eq!(clamps(None, None), None);
        assert_eq!(clamps(Some(S), None), Some(D));
        assert_eq!(clamps(None, Some(DEFAULT_K_LOW)), Some(L));
        assert_eq!(clamps(Some(S), Some(DEFAULT_K_LOW)), Some(B));
        // The weight the high switch gives holds for the low bound too.
        let c = clamps(Some(Settings { k: 1.5, alpha: 0.8 }), Some(2.0)).unwrap();
        assert_eq!(c, Clamps { high: Some(1.5), low: Some(2.0), alpha: 0.8 });
        // The shader's permutations: only the bounds that are on.
        assert!(shader(true, false).starts_with("#define CLAMP_HIGH 1\n#define CLAMP_LOW 0\n"));
        assert!(shader(false, true).starts_with("#define CLAMP_HIGH 0\n#define CLAMP_LOW 1\n"));
        assert!(shader(true, true).starts_with("#define CLAMP_HIGH 1\n#define CLAMP_LOW 1\n"));
    }

    #[test]
    fn a_spike_over_its_history_is_brought_to_k_times_the_brightest_history_keeping_its_hue() {
        let history = [1.0, 0.9, 1.0, 1.1, 1.0, 0.8, 1.0, 1.0, 0.95];
        // Neighbours around the bound and below: a spike among noise.
        let neighbours = [1.0, 1.3, 0.9, 1.0, 1.2, 1.0, 0.8, 1.1];
        let colour = [8.0, 4.0, 2.0];
        for c in [D, B] {
            let (out, kept, streak, what) = bound(colour, neighbours, history, 1.0, up(0), c);
            assert_eq!(what, Outcome::Bounded);
            let b = DEFAULT_K * 1.1;
            assert!((luma(out) - b).abs() < 1e-4, "{}", luma(out));
            assert!((out[0] / out[1] - 2.0).abs() < 1e-5 && (out[1] / out[2] - 2.0).abs() < 1e-5);
            // The history takes the bounded light, not the spike.
            assert!((kept - (0.9 * 1.0 + 0.1 * b)).abs() < 1e-5);
            assert_eq!(streak, up(1));
        }
        // The low bound alone leaves a spike up as it is.
        assert_eq!(bound(colour, neighbours, history, 1.0, up(0), L).3, Outcome::Kept);
    }

    #[test]
    fn a_dark_point_under_its_history_is_raised_to_the_darkest_history_over_k_low() {
        let history = [1.0, 0.9, 1.0, 1.1, 1.0, 0.8, 1.0, 1.0, 0.95];
        // Neighbours around the history: a dark point among the reflection.
        let neighbours = [1.0, 0.5, 0.9, 1.0, 1.2, 1.0, 0.8, 1.1];
        let colour = [0.1, 0.05, 0.025];
        let floor = 0.8 / DEFAULT_K_LOW;
        for c in [L, B] {
            let (out, kept, streak, what) = bound(colour, neighbours, history, 1.0, up(0), c);
            assert_eq!(what, Outcome::Raised);
            assert!((luma(out) - floor).abs() < 1e-5, "{}", luma(out));
            // Its own light, and the same of each channel from grey neighbours.
            let added = floor - luma(colour);
            assert!((0..3).all(|i| (out[i] - colour[i] - added).abs() < 1e-5), "{out:?}");
            assert!((kept - (0.9 * 1.0 + 0.1 * floor)).abs() < 1e-5);
            assert_eq!(streak, down(1));
        }
        // The high bound alone leaves it as it is.
        assert_eq!(bound(colour, neighbours, history, 1.0, up(0), D).3, Outcome::Kept);
        // Just over the floor: kept.
        let at = [floor * 1.001; 3];
        assert_eq!(bound(at, neighbours, history, 1.0, up(0), L).3, Outcome::Kept);
        // A dark history raises nothing.
        assert_eq!(bound([0.0001; 3], [0.0; 8], [0.0; 9], 0.0, up(0), L).3, Outcome::Kept);
    }

    #[test]
    fn a_dark_point_is_raised_in_its_neighbours_hue_not_its_own() {
        // A road under the headlights, warm, and a point they miss: the
        // sky's light alone, blue. Scaled, it came out twice as blue as red.
        let road = [1.0, 0.8, 0.6];
        let missed = [0.01, 0.012, 0.02];
        let (out, _, _, what) = super::bound(missed, [road; 8], [luma(road); 9], luma(road), up(0), L);
        assert_eq!(what, Outcome::Raised);
        assert!((luma(out) - luma(road) / DEFAULT_K_LOW).abs() < 1e-5, "{}", luma(out));
        assert!((out[2] / out[0] - 0.6).abs() < 0.03, "{out:?}");
        // A neighbour's negative channel takes no light away.
        let mut n = [road; 8];
        n[0] = [-5.0, 0.0, 0.0];
        let (out, _, _, what) = super::bound(missed, n, [luma(road); 9], luma(road), up(0), L);
        assert_eq!(what, Outcome::Raised);
        assert!((out[2] / out[0] - 0.6).abs() < 0.03, "{out:?}");
    }

    #[test]
    fn a_black_point_is_left_as_it_is_not_raised_from_its_noise() {
        let history = [1.0; 9];
        let floor = 1.0 / DEFAULT_K_LOW;
        for colour in [[0.0; 3], [-0.1, 0.0, 0.0], [floor * DARKEST_RAISED * 0.5; 3]] {
            let (out, kept, streak, what) = bound(colour, [1.0; 8], history, 1.0, down(2), B);
            assert_eq!((out, streak, what), (colour, Streak::default(), Outcome::Kept), "{colour:?}");
            assert!((kept - (0.9 + 0.1 * luma(colour))).abs() < 1e-6);
        }
        // Just over the share: raised.
        let dim = [floor * DARKEST_RAISED * 2.0; 3];
        assert_eq!(bound(dim, [1.0; 8], history, 1.0, up(0), L).3, Outcome::Raised);
    }

    #[test]
    fn light_at_or_under_the_bound_passes_as_it_is() {
        let history = [1.0; 9];
        let at = [1.0; 3];
        let (out, kept, streak, what) = bound(at, [0.0; 8], history, 1.0, up(3), D);
        assert_eq!((out, streak, what), (at, Streak::default(), Outcome::Kept));
        assert!((kept - (0.9 + 0.1 * luma(at))).abs() < 1e-5);
        let dim = [0.2, 0.2, 0.2];
        assert_eq!(bound(dim, [0.0; 8], history, 1.0, up(0), D).3, Outcome::Kept);
        // Between the two bounds: kept by both.
        for c in [D, L, B] {
            assert_eq!(bound([0.9; 3], [0.0; 8], history, 1.0, up(0), c).3, Outcome::Kept);
            assert_eq!(bound([1.2; 3], [0.0; 8], history, 1.0, up(0), c).3, Outcome::Kept);
        }
    }

    #[test]
    fn light_that_comes_on_around_the_pixel_is_not_a_spike() {
        // A flash: every neighbour above the bound too.
        let (out, kept, _, what) = bound([5.0; 3], [4.0; 8], [1.0; 9], 1.0, up(0), D);
        assert_eq!((out, what), ([5.0; 3], Outcome::LightChanged));
        assert!((kept - (0.9 + 0.1 * 5.0)).abs() < 1e-5);
        // From a black history: not held at black.
        assert_eq!(bound([0.5; 3], [0.4; 8], [0.0; 9], 0.0, up(0), D).3, Outcome::LightChanged);
        // One neighbour under the bound: bounded.
        let mut n = [4.0; 8];
        n[7] = 1.0;
        assert_eq!(bound([5.0; 3], n, [1.0; 9], 1.0, up(0), D).3, Outcome::Bounded);
    }

    #[test]
    fn a_shadow_that_comes_over_the_pixel_is_not_a_dark_point() {
        // Every neighbour under the low bound too: the light went down there.
        let (out, kept, _, what) = bound([0.2; 3], [0.25; 8], [1.0; 9], 1.0, up(0), L);
        assert_eq!((out, what), ([0.2; 3], Outcome::LightChanged));
        assert!((kept - (0.9 + 0.1 * 0.2)).abs() < 1e-5);
        // One neighbour over the bound: raised.
        let mut n = [0.25; 8];
        n[3] = 1.0;
        assert_eq!(bound([0.2; 3], n, [1.0; 9], 1.0, up(0), L).3, Outcome::Raised);
    }

    #[test]
    fn a_light_that_stays_is_released_after_the_frames_bounded_in_a_row() {
        let mut streak = up(0);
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
    fn a_shadow_that_stays_is_released_after_the_frames_raised_in_a_row() {
        let mut streak = up(0);
        let mut history = 1.0f32;
        let mut released = None;
        // The neighbours stay lit: only the release lets the shadow through.
        for frame in 0..20 {
            let (_, kept, s, what) = bound([0.1; 3], [1.0; 8], [history; 9], history, streak, L);
            if what == Outcome::Released {
                released = Some(frame);
                break;
            }
            assert_eq!(what, Outcome::Raised);
            (history, streak) = (kept, s);
        }
        assert_eq!(released, Some(RELEASE as usize));
    }

    #[test]
    fn a_run_the_other_way_starts_again() {
        let history = [1.0; 9];
        // Raised the frames before: a spike up is bounded from 1, not released.
        let (_, _, s, what) = bound([5.0; 3], [1.0; 8], history, 1.0, down(RELEASE), B);
        assert_eq!((s, what), (up(1), Outcome::Bounded));
        // Brought down the frames before: a dark point is raised from 1.
        let (_, _, s, what) = bound([0.1; 3], [1.0; 8], history, 1.0, up(RELEASE), B);
        assert_eq!((s, what), (down(1), Outcome::Raised));
        // The same way: released.
        assert_eq!(bound([0.1; 3], [1.0; 8], history, 1.0, down(RELEASE), B).3, Outcome::Released);
        assert_eq!(bound([5.0; 3], [1.0; 8], history, 1.0, up(RELEASE), B).3, Outcome::Released);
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
        let depths = [0x0000u16, 0x3c00, 0x3800, 0x0001, 0x2abc, 0x3fff];
        for &l in &lumas {
            for &d in &depths {
                for frames in 0..=RELEASE {
                    for low in [false, true] {
                        let s = Streak { frames, low };
                        // The depth comes back without its lowest bit.
                        assert_eq!(unpack(pack(l, d, s)), (l, d & 0x3ffe, s), "{l:#x} {d:#x} {s:?}");
                    }
                }
            }
        }
        // A luminance of -0 and a depth of -0 read as 0, not as frames bounded.
        assert_eq!(unpack(pack(0x8000, 0x8000, up(0))), (0, 0, up(0)));
        // Every frame count up to the release, both ways, with the largest
        // halves, stays apart.
        let words: Vec<u32> =
            (0..=RELEASE).flat_map(|f| [pack(0x7bef, 0x3fff, up(f)), pack(0x7bef, 0x3fff, down(f))]).collect();
        for (i, a) in words.iter().enumerate() {
            assert!(words[i + 1..].iter().all(|b| b != a));
        }
        // The depth without its lowest bit is still well within the tolerance.
        let d = f32::from_bits(0x3f00_0000); // 0.5
        let lost = d * 2f32.powi(-10);
        assert!(same_surface(d, d - lost));
    }

    #[test]
    fn the_share_is_counted_in_thousandths() {
        assert_eq!(per_mille(0, 0), 0.0);
        assert!((per_mille(5, 10_000) - 0.5).abs() < 1e-12);
    }

    #[cfg(windows)]
    #[test]
    fn the_shader_compiles_with_either_bound_and_both() {
        for (high, low) in [(true, false), (false, true), (true, true)] {
            crate::host::compile(&shader(high, low), windows::core::s!("main"), windows::core::s!("cs_5_1"))
                .unwrap_or_else(|e| panic!("the spike shader, high {high} low {low}: {e}"));
        }
    }
}
