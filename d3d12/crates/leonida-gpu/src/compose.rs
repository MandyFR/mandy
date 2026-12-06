//! Two presented planes as one image: the console's display puts the second
//! (the interface) over the first (the scene), each scaled to the screen.
//! Grand Theft Auto VI presents so on Series S.

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{PCSTR, s};

use crate::host::Host;

const SOURCE: &str = r#"
#define RS "DescriptorTable(SRV(t0, numDescriptors=2), visibility=SHADER_VISIBILITY_PIXEL), RootConstants(num32BitConstants=2, b0, visibility=SHADER_VISIBILITY_PIXEL), StaticSampler(s0, filter=FILTER_MIN_MAG_MIP_LINEAR, addressU=TEXTURE_ADDRESS_CLAMP, addressV=TEXTURE_ADDRESS_CLAMP)"
Texture2D<float4> scene : register(t0);
Texture2D<float4> over : register(t1);
SamplerState smooth_ : register(s0);
struct V { float4 at : SV_Position; float2 uv : TEXCOORD0; };
[RootSignature(RS)]
V vs(uint id : SV_VertexID) {
    V v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.at = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}
// Leonida: the scene sharpened before the interface goes over it (SHARPEN, 0 to 1, set when the pass is made from
// LEONIDA_SHARPEN). Contrast-adaptive, after the idea of AMD FidelityFX CAS (MIT): each pixel is pushed away from
// its four neighbours by an amount that shrinks where the neighbourhood already spans much of the range, so soft
// areas gain detail and hard edges get no halo; the result stays inside the neighbourhood's range.
float3 at(float2 uv) { return scene.SampleLevel(smooth_, uv, 0).rgb; }
float3 sharpened(float2 uv) {
    float3 g = at(uv);
    if (SHARPEN <= 0.0) return g;
    float w, h;
    scene.GetDimensions(w, h);
    float2 t = 1.0 / float2(w, h);
    float3 l = at(uv - float2(t.x, 0)), r = at(uv + float2(t.x, 0));
    float3 u = at(uv - float2(0, t.y)), d = at(uv + float2(0, t.y));
    float3 lo = min(g, min(min(l, r), min(u, d)));
    float3 hi = max(g, max(max(l, r), max(u, d)));
    float3 amp = sqrt(saturate(min(lo, 1.0 - hi) / max(hi, 1e-4)));
    float3 k = -amp * lerp(0.125, 0.2, saturate(SHARPEN));
    float3 c = (g + (l + r + u + d) * k) / (1.0 + 4.0 * k);
    return clamp(c, lo, hi);
}
// A clamp to [0,1] that is safe for NaN and infinity (CLEAN, set when the pass is made from LEONIDA_COMPOSE_NAN):
// saturate() makes a NaN 0, which showed as black specks and a black sun where the upscaler or frame generation
// handed one over (sun glints on water). Here a NaN becomes 1, +infinity 1, a negative value and -infinity 0. The
// test is on the bits: the compiler may fold x != x or isnan() away.
// From aki-gta6/aki-runtime 33c21b9 (Aki-Developer), GPL-3.0.
float clean1(float x) {
#if CLEAN
    return (asuint(x) & 0x7FFFFFFFu) > 0x7F800000u ? 1.0 : saturate(x);
#else
    return saturate(x);
#endif
}
float3 clean(float3 x) {
    return float3(clean1(x.r), clean1(x.g), clean1(x.b));
}
// Leonida: the interface plane's place in the picture (OVER_BOX: left, top, right, bottom as fractions of it), set
// only when the pass is made for a 16:9 interface centred in an output of another shape (`overlay_box`,
// LEONIDA_OUTPUT_ASPECT); outside the box there is no interface. Without OVER_BOX, OVER_AT is the full-screen sample
// it always was, token for token, so the program is the same. After Darner (TrustNo1/Darner, GPL-3.0-or-later) #143
// (its compose.rs `plane` and `Placement::center_legacy_ui`).
// Leonida: SCENE_ONLY (`LEONIDA_FG_HUDLESS_PLANES`, `Composer::record_scene_only`): no interface at all, the scene
// sharpened and clamped as under it, for frame generation's picture without the interface.
#if defined(SCENE_ONLY)
#define OVER_AT(uv) float4(0, 0, 0, 0)
#elif defined(OVER_BOX)
float4 over_at(float2 uv) {
    float4 place = OVER_BOX;
    float2 f = (uv - place.xy) / (place.zw - place.xy);
    if (any(f < 0) || any(f > 1)) return 0;
    return over.SampleLevel(smooth_, f, 0);
}
#define OVER_AT(uv) over_at(uv)
#else
#define OVER_AT(uv) over.SampleLevel(smooth_, uv, 0)
#endif
// Leonida: the scene's look, set at each present as root constants (`Look`), so the F1 menu changes it without a new
// pipeline: `exposure` multiplies the scene's linear light (2^EV, `EXPOSURE_ENV`; 1 is off) and `shadow_lift` raises
// its dark pixels (`SHADOW_LIFT_ENV`, SDR only; 0 is off), both after the sharpening and before the interface goes
// over it, so the interface keeps its own colour. With both off the scene is the one it was. After TrustNo1/Darner's
// compose.rs (DARNER_EXPOSURE, DARNER_SHADOW_LIFT), GPL-3.0-or-later.
cbuffer Look : register(b0) { float exposure; float shadow_lift; };
// An SDR scene (gamma 2.2): exposed in linear light, then its darks lifted in display space, where bright and
// saturated pixels are left alone (`dark` is 0 from half the range up).
float3 looked(float3 s) {
    if (exposure != 1.0) {
        s = pow(clean(pow(max(s, 0), 2.2) * exposure), 1.0 / 2.2);
    }
    float dark = saturate(1.0 - 2.0 * max(s.r, max(s.g, s.b)));
    return s + shadow_lift * dark * dark;
}
[RootSignature(RS)]
float4 ps(V v) : SV_Target {
    float3 s = looked(sharpened(v.uv));
    float4 o = OVER_AT(v.uv);
    return float4(clean(o.rgb + s * (1 - clean1(o.a))), 1);
}
"#;

/// Leonida: the entry point used instead of `ps` while the swap chain shows HDR10 (`crate::host::hdr`): the scene
/// plane is PQ (BT.2020), the interface plane SDR (gamma 2.2, BT.709, premultiplied); the interface is put over
/// the scene in linear light at paper white (`PAPER_WHITE`, nits) and the sum written back in PQ. Compiled only
/// then, after [`SOURCE`] and `crate::host::hdr::HLSL`: without HDR the composer is the same program as before.
/// After TrustNo1/Darner's compose.rs (CodeFloe PR #174, Robbie Groenewoudt), GPL-3.0-or-later.
const PQ_SOURCE: &str = r#"
[RootSignature(RS)]
float4 ps_pq(V v) : SV_Target {
    float3 s = sharpened(v.uv);
    float4 o = OVER_AT(v.uv);
    float a = clean1(o.a);
    float3 ui = a > 0 ? sdr_to_linear2020(o.rgb / a, PAPER_WHITE) : 0;
    // Leonida: the exposure on the scene's linear light, under the interface (`EXPOSURE_ENV`; `Look` in SOURCE).
    return float4(clean(linear_to_pq(ui * a + pq_to_linear(clean(s)) * exposure * (1 - a))), 1);
}
"#;

/// Whether a composer for a swap chain of `format` writes PQ: an HDR10 buffer the swap chain shows as HDR10.
pub(crate) fn pq_for(format: DXGI_FORMAT) -> bool {
    format == DXGI_FORMAT_R10G10B10A2_UNORM && crate::host::hdr::active()
}

/// [`source`] with the HDR10 entry point after it ([`PQ_SOURCE`]), its interface at `paper_white` nits.
fn pq_source(sharpen: f32, clean: bool, over_box: Option<[f32; 4]>, paper_white: f32) -> String {
    format!(
        "{}\n#define PAPER_WHITE {paper_white:.1}\n{}{PQ_SOURCE}",
        source(sharpen, clean, over_box),
        crate::host::hdr::HLSL
    )
}

/// Leonida: `LEONIDA_OUTPUT_ASPECT_SIZE=<width>x<height>`, the output size `LEONIDA_OUTPUT_ASPECT` wrote into the
/// title. Not a setting: the runner (`apps/leonida/src/run.rs`, `output_aspect_size`) sets it once the loader has
/// written the aspect, and takes it away otherwise. Read here only: with an output of another shape than 16:9 the
/// title's 16:9 interface plane is centred in the picture at its own shape ([`overlay_box`]). After Darner
/// (TrustNo1/Darner, GPL-3.0-or-later) #143 (`DARNER_NATIVE_OUTPUT`).
const OUTPUT_ASPECT_SIZE_ENV: &str = "LEONIDA_OUTPUT_ASPECT_SIZE";

/// `<width>x<height>` (or `X`), both above zero; anything else is no size.
fn parse_size(value: Option<&str>) -> Option<(u32, u32)> {
    let (w, h) = value?.trim().split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// The output the interface is centred in, from [`OUTPUT_ASPECT_SIZE_ENV`]'s `value`: a size of another shape than
/// 16:9. Unset, not a size, or 16:9: `None`, and the composer is the one it was.
fn centring_output(value: Option<&str>) -> Option<(u32, u32)> {
    parse_size(value).filter(|&(w, h)| u64::from(w) * 9 != u64::from(h) * 16)
}

/// [`centring_output`] of the environment, read once (at the first two-plane present, after the runner set it).
pub(crate) fn output_aspect() -> Option<(u32, u32)> {
    static SIZE: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *SIZE.get_or_init(|| {
        let size = centring_output(std::env::var(OUTPUT_ASPECT_SIZE_ENV).ok().as_deref());
        if let Some((width, height)) = size {
            tracing::info!(
                width,
                height,
                "LEONIDA_OUTPUT_ASPECT: the title's 16:9 interface plane is centred in the picture at its own shape"
            );
        }
        size
    })
}

/// Where a legacy 16:9 interface plane of `overlay` (width, height) goes in a picture of `picture`'s size: at its own
/// shape, centred, the full height in a wider picture (21:9, 32:9: pillarboxed), the full width in a narrower one
/// (16:10, 4:3: letterboxed), as left, top, right, bottom fractions of the picture. `None` when the plane is not 16:9
/// or the picture is (within a pixel): it is stretched over the whole picture as before. Darner #143's
/// `Placement::center_legacy_ui`, without its source and destination rectangles (Mandy's planes have none).
pub(crate) fn center_legacy_ui(
    (source_width, source_height): (u64, u32),
    (width, height): (u32, u32),
) -> Option<[f32; 4]> {
    if source_height == 0 || source_width * 9 != u64::from(source_height) * 16 || width == 0 || height == 0 {
        return None;
    }
    let band = (u64::from(height) * 16 + 4) / 9;
    if band < u64::from(width) {
        let left = (u64::from(width) - band) / 2;
        return Some([left as f32 / width as f32, 0.0, (left + band) as f32 / width as f32, 1.0]);
    }
    let band = (u64::from(width) * 9 + 8) / 16;
    if band >= u64::from(height) {
        return None;
    }
    let top = (u64::from(height) - band) / 2;
    Some([0.0, top as f32 / height as f32, 1.0, (top + band) as f32 / height as f32])
}

/// The interface plane's place for this present ([`center_legacy_ui`]), only while `LEONIDA_OUTPUT_ASPECT` gave
/// the title an output of another shape than 16:9 ([`output_aspect`]); else `None`, as always before.
pub(crate) fn overlay_box(overlay: (u64, u32), picture: (u32, u32)) -> Option<[f32; 4]> {
    output_aspect()?;
    center_legacy_ui(overlay, picture)
}

/// Whether the composer's clamp keeps a NaN from coming out black (`clean1` in [`SOURCE`]). On by default;
/// `LEONIDA_COMPOSE_NAN=0`: plain `saturate`, as before.
fn clean() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_COMPOSE_NAN").is_none_or(|v| v != "0"))
}

/// [`SOURCE`] with its two settings in front, and the interface plane's place when it is centred (`OVER_BOX`,
/// [`overlay_box`]; `None`: nothing more, the program it always was).
fn source(sharpen: f32, clean: bool, over_box: Option<[f32; 4]>) -> String {
    let place = over_box
        .map(|[l, t, r, b]| format!("#define OVER_BOX float4({l:.8}, {t:.8}, {r:.8}, {b:.8})\n"))
        .unwrap_or_default();
    format!("#define SHARPEN {sharpen:.3}\n#define CLEAN {}\n{place}{SOURCE}", u8::from(clean))
}

/// Leonida: how much the scene is sharpened before the interface goes over it (`LEONIDA_SHARPEN`, 0 to 1;
/// default 0.6; 0: off). The title renders 1280x720 on Series S and DLSS takes it to 1920x1080; the DLSS
/// release the launcher fetches ignores its own sharpness setting, so without this nothing sharpens the picture.
fn sharpen() -> f32 {
    static SET: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SET.get_or_init(|| {
        std::env::var("LEONIDA_SHARPEN")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(0.6, |v| v.clamp(0.0, 1.0))
    })
}

/// Leonida: the scene's exposure offset in EV (`LEONIDA_EXPOSURE`, -2 to +2; unset or 0: off), its linear light
/// multiplied by 2^EV under the interface, in SDR and HDR10 alike. The value at the start; the F1 menu changes it while
/// the game runs ([`set_exposure`]). After TrustNo1/Darner's `DARNER_EXPOSURE` (GPL-3.0-or-later).
const EXPOSURE_ENV: &str = "LEONIDA_EXPOSURE";

/// Leonida: how much the dark pixels of an SDR scene are raised (`LEONIDA_SHADOW_LIFT`, 0 to 0.3; unset or 0: off),
/// by `lift * dark^2` in display space with `dark = saturate(1 - 2 * max(r, g, b))`, before the interface; highlights
/// and the interface stay as they are, and an HDR10 scene is left alone. The value at the start; the F1 menu changes
/// it while the game runs ([`set_shadow_lift`]). After TrustNo1/Darner's `DARNER_SHADOW_LIFT` (GPL-3.0-or-later).
const SHADOW_LIFT_ENV: &str = "LEONIDA_SHADOW_LIFT";

/// An EV offset from the switch's text: a finite number, clamped to -2..=2; anything else is 0. (Darner's.)
fn parse_exposure(value: Option<&str>) -> f32 {
    value
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .clamp(-2.0, 2.0)
}

/// A shadow lift from the switch's text: a finite number, clamped to 0..=0.3; anything else is 0. (Darner's.)
fn parse_shadow_lift(value: Option<&str>) -> f32 {
    value
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, 0.3)
}

/// The factor on linear light for an offset of `ev` stops: +1 EV doubles it, -1 EV halves it, 0 leaves it.
fn exposure_scale(ev: f32) -> f32 {
    ev.exp2()
}

/// The composer's `Look` constants now, as bits: the exposure's factor and the shadow lift. Read from the switches at
/// the first present, then changed by the F1 menu: one load each per present.
fn look() -> &'static [std::sync::atomic::AtomicU32; 2] {
    use std::sync::atomic::AtomicU32;
    static LOOK: std::sync::OnceLock<[AtomicU32; 2]> = std::sync::OnceLock::new();
    LOOK.get_or_init(|| {
        let ev = parse_exposure(std::env::var(EXPOSURE_ENV).ok().as_deref());
        let lift = parse_shadow_lift(std::env::var(SHADOW_LIFT_ENV).ok().as_deref());
        if ev != 0.0 || lift != 0.0 {
            tracing::info!(exposure_ev = ev, shadow_lift = lift, "the scene's exposure and shadow lift (LEONIDA_EXPOSURE, LEONIDA_SHADOW_LIFT)");
        }
        [AtomicU32::new(exposure_scale(ev).to_bits()), AtomicU32::new(lift.to_bits())]
    })
}

/// The F1 menu set `LEONIDA_EXPOSURE` to `value` (empty: off): the next present shows it.
pub(crate) fn set_exposure(value: &str) {
    let ev = parse_exposure(Some(value));
    look()[0].store(exposure_scale(ev).to_bits(), std::sync::atomic::Ordering::Relaxed);
    tracing::info!(exposure_ev = ev, "F1: the scene's exposure (LEONIDA_EXPOSURE)");
}

/// The F1 menu set `LEONIDA_SHADOW_LIFT` to `value` (empty: off): the next present shows it.
pub(crate) fn set_shadow_lift(value: &str) {
    let lift = parse_shadow_lift(Some(value));
    look()[1].store(lift.to_bits(), std::sync::atomic::Ordering::Relaxed);
    tracing::info!(shadow_lift = lift, "F1: the scene's shadow lift (LEONIDA_SHADOW_LIFT)");
}

/// The `Look` root constants for this present (root parameter 1 of the composer's signature).
fn look_constants() -> [u32; 2] {
    let [exposure, lift] = look();
    [exposure.load(std::sync::atomic::Ordering::Relaxed), lift.load(std::sync::atomic::Ordering::Relaxed)]
}

pub(crate) struct Composer {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    views: Vec<ID3D12DescriptorHeap>,
    step: u32,
    /// It writes PQ ([`pq_for`]).
    pq: bool,
    /// Leonida: what a variant with the interface centred is made from (`LEONIDA_OUTPUT_ASPECT`, [`overlay_box`]):
    /// the vertex program, the swap chain's format and the paper white the PQ program was made with.
    vs: ID3DBlob,
    format: DXGI_FORMAT,
    paper_white: f32,
    /// The pixel programs with the interface centred, by its place, made at the first present that needs one; `None`
    /// when one could not be made (then the interface is stretched, as before). Empty unless the switch is applied;
    /// kept as long as the composer, so no present in flight loses its pipeline.
    centred: Vec<([f32; 4], Option<ID3D12PipelineState>)>,
    /// Leonida: the pipeline that draws the scene alone (`SCENE_ONLY`, [`Composer::record_scene_only`]), made at the
    /// first present that asks for it; `Some(None)` when it could not be made (said once, nothing tagged).
    scene_only: Option<Option<ID3D12PipelineState>>,
    /// Leonida: per presenter slot (as `views`), the texture the scene alone is drawn into and its size; another
    /// size makes it again (the swap chain's buffers were made again then, after every submission finished).
    hudless: Vec<Option<(ID3D12Resource, [u32; 2])>>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Composer {}
// SAFETY: as above.
unsafe impl Sync for Composer {}

fn compile(entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
    compile_source(&source(sharpen(), clean(), None), entry, target)
}

/// The composer's pipeline: the full-screen triangle `vs`, the pixel program `ps`, one target of `format`.
fn pipeline(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    vs: &ID3DBlob,
    ps: &ID3DBlob,
    format: DXGI_FORMAT,
) -> windows::core::Result<ID3D12PipelineState> {
    // SAFETY: the blobs and the root signature live through the call.
    unsafe {
        let code = |b: &ID3DBlob| D3D12_SHADER_BYTECODE {
            pShaderBytecode: b.GetBufferPointer(),
            BytecodeLength: b.GetBufferSize(),
        };
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(root),
            VS: code(vs),
            PS: code(ps),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        desc.RTVFormats[0] = format;
        desc.BlendState.RenderTarget[0].RenderTargetWriteMask =
            D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        device.CreateGraphicsPipelineState(&desc)
    }
}

fn compile_source(source: &str, entry: PCSTR, target: PCSTR) -> windows::core::Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    // SAFETY: the source and names live through the call; the out pointer is
    // ours.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("compose"),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            None,
        )?;
    }
    code.ok_or_else(windows::core::Error::empty)
}

impl Composer {
    pub(crate) fn new(host: &Host, format: DXGI_FORMAT) -> windows::core::Result<Self> {
        let pq = pq_for(format);
        let white = if pq { crate::host::hdr::paper_white() } else { 0.0 };
        let (vs, ps) = if pq {
            let source = pq_source(sharpen(), clean(), None, white);
            tracing::info!(paper_white = white, "HDR: the composer writes PQ, the interface at paper white");
            (compile_source(&source, s!("vs"), s!("vs_5_1"))?, compile_source(&source, s!("ps_pq"), s!("ps_5_1"))?)
        } else {
            (compile(s!("vs"), s!("vs_5_1"))?, compile(s!("ps"), s!("ps_5_1"))?)
        };
        let device = &host.device;
        // SAFETY: the blob's own bytes, alive through the call.
        let root: ID3D12RootSignature = unsafe {
            let bytes = std::slice::from_raw_parts(vs.GetBufferPointer().cast::<u8>(), vs.GetBufferSize());
            device.CreateRootSignature(0, bytes)?
        };
        let pso = pipeline(device, &root, &vs, &ps, format)?;
        Ok(Composer {
            root,
            pso,
            views: Vec::new(),
            // SAFETY: a plain query.
            step: unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) },
            pq,
            vs,
            format,
            paper_white: white,
            centred: Vec::new(),
            scene_only: None,
            hudless: Vec::new(),
        })
    }

    /// It writes PQ ([`pq_for`]).
    pub(crate) fn pq(&self) -> bool {
        self.pq
    }

    /// Leonida: the pipeline with the interface at `place` ([`overlay_box`]), made the first time (a compile, once
    /// per place: one place a run, as the output's size is). `None` when it could not be made, said once: the
    /// interface is then stretched over the picture as before. The root signature is the stock one: the place is
    /// in the program (`OVER_BOX`), not a constant. After Darner (TrustNo1/Darner, GPL-3.0-or-later) #143.
    fn centred(&mut self, device: &ID3D12Device, place: [f32; 4]) -> Option<ID3D12PipelineState> {
        if let Some((_, pso)) = self.centred.iter().find(|(p, _)| *p == place) {
            return pso.clone();
        }
        let made = if self.pq {
            compile_source(&pq_source(sharpen(), clean(), Some(place), self.paper_white), s!("ps_pq"), s!("ps_5_1"))
        } else {
            compile_source(&source(sharpen(), clean(), Some(place)), s!("ps"), s!("ps_5_1"))
        }
        .and_then(|ps| pipeline(device, &self.root, &self.vs, &ps, self.format));
        let pso = match made {
            Ok(pso) => {
                tracing::info!(
                    ?place,
                    pq = self.pq,
                    "the 16:9 interface centred in the picture (LEONIDA_OUTPUT_ASPECT)"
                );
                Some(pso)
            }
            Err(err) => {
                tracing::warn!(
                    %err,
                    ?place,
                    "the centred interface's pipeline was not made: the interface is stretched over the picture"
                );
                None
            }
        };
        self.centred.push((place, pso.clone()));
        pso
    }

    /// Draws the two planes over `width` x `height` of `back` from (`left`, `top`).
    /// Each presenter command-list slot owns its own pair of SRVs. The swap
    /// chain may have several outstanding presents; the slot is selected by
    /// the completion fence, and its descriptors are only overwritten on reuse.
    /// Leonida: `over_box`, the interface plane's place in the picture when it is centred ([`overlay_box`]); `None`
    /// (always, unless `LEONIDA_OUTPUT_ASPECT` gave the title an output of another shape than 16:9): over all of it,
    /// with the stock pipeline.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &mut self,
        host: &Host,
        slot: usize,
        list: &ID3D12GraphicsCommandList,
        planes: [(&ID3D12Resource, DXGI_FORMAT); 2],
        back: &ID3D12Resource,
        ((left, top), (width, height)): ((u32, u32), (u32, u32)),
        over_box: Option<[f32; 4]>,
    ) -> windows::core::Result<()> {
        let centred = over_box.and_then(|place| self.centred(&host.device, place));
        while self.views.len() <= slot {
            let heap = unsafe {
                host.device
                    .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                        NumDescriptors: 2,
                        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                        NodeMask: 0,
                    })?
            };
            self.views.push(heap);
        }
        let views = &self.views[slot];
        // SAFETY: an open list; the views are made in slots no frame in flight
        // reads; live textures.
        unsafe {
            let (cpu, gpu) = (
                views.GetCPUDescriptorHandleForHeapStart(),
                views.GetGPUDescriptorHandleForHeapStart(),
            );
            for (i, plane) in planes.iter().enumerate() {
                let at = D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: cpu.ptr + (i * self.step as usize),
                };
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: plane.1,
                    ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D12_TEX2D_SRV {
                            MipLevels: 1,
                            ..Default::default()
                        },
                    },
                };
                host.device
                    .CreateShaderResourceView(Some(plane.0), Some(&desc), at);
            }
            let rtv = host.rtv(Some(back), None);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.SetDescriptorHeaps(&[Some(views.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(centred.as_ref().unwrap_or(&self.pso));
            list.SetGraphicsRootDescriptorTable(0, gpu);
            // Leonida: the scene's exposure and shadow lift (`Look`: [`EXPOSURE_ENV`], [`SHADOW_LIFT_ENV`]).
            let look = look_constants();
            list.SetGraphicsRoot32BitConstants(1, look.len() as u32, look.as_ptr().cast(), 0);
            list.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
            // Leonida: the picture's place in `back`, which is larger when bars go around it (`crate::aspect`).
            list.RSSetViewports(&[D3D12_VIEWPORT {
                TopLeftX: left as f32,
                TopLeftY: top as f32,
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
                left: left as i32,
                top: top as i32,
                right: (left + width) as i32,
                bottom: (top + height) as i32,
            }]);
            list.DrawInstanced(3, 1, 0, 0);
        }
        Ok(())
    }

    /// Leonida (`LEONIDA_FG_HUDLESS_PLANES`): right after [`Composer::record`] of the same `slot` into the same open
    /// `list`, with the scene plane still a shader resource: the scene alone, sharpened and clamped (and in PQ) as
    /// under the interface, drawn into a texture of ours of the swap chain's format and `size` (the back buffer's,
    /// the picture filling it). That is the back buffer without the title's interface, which frame generation is
    /// given as `kBufferTypeHUDLessColor`. The texture is left a copy's destination, the state the tag says.
    /// `None` when the pipeline or the texture could not be made (said once). Ported from Darner (TrustNo1/Darner,
    /// GPL-3.0-or-later) `streamline.rs` `present_begins`, which tags its scene plane itself: here the scene is
    /// sharpened and composed into 10 bits under Streamline, so the plane as it is would not be the back buffer.
    pub(crate) fn record_scene_only(
        &mut self,
        host: &Host,
        slot: usize,
        list: &ID3D12GraphicsCommandList,
        size: [u32; 2],
    ) -> Option<ID3D12Resource> {
        if self.scene_only.is_none() {
            let source = if self.pq {
                pq_source(sharpen(), clean(), None, self.paper_white)
            } else {
                source(sharpen(), clean(), None)
            };
            let entry = if self.pq { s!("ps_pq") } else { s!("ps") };
            let made = compile_source(&format!("#define SCENE_ONLY 1\n{source}"), entry, s!("ps_5_1"))
                .and_then(|ps| pipeline(&host.device, &self.root, &self.vs, &ps, self.format));
            self.scene_only = Some(match made {
                Ok(pso) => Some(pso),
                Err(err) => {
                    tracing::warn!(%err, "frame generation: the scene-alone pipeline was not made; no picture without the interface is tagged (LEONIDA_FG_HUDLESS_PLANES)");
                    None
                }
            });
        }
        let pso = self.scene_only.clone().flatten()?;
        while self.hudless.len() <= slot {
            self.hudless.push(None);
        }
        if self.hudless[slot].as_ref().is_none_or(|(_, made)| *made != size) {
            match scene_texture(&host.device, size, self.format) {
                Ok(texture) => self.hudless[slot] = Some((texture, size)),
                Err(err) => {
                    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        tracing::warn!(%err, ?size, "frame generation: no texture for the scene alone; no picture without the interface is tagged (LEONIDA_FG_HUDLESS_PLANES)");
                    }
                    return None;
                }
            }
        }
        let (texture, _) = self.hudless[slot].clone()?;
        let views = self.views.get(slot)?;
        let [width, height] = size;
        // SAFETY: an open list; the views of this slot were just written by `record`; live textures; ours is a
        // copy's destination between presents and a render target only here.
        unsafe {
            list.ResourceBarrier(&[crate::host::transition(
                &texture,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            let rtv = host.rtv(Some(&texture), None);
            list.OMSetRenderTargets(1, Some(&rtv), false, None);
            list.SetDescriptorHeaps(&[Some(views.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&pso);
            list.SetGraphicsRootDescriptorTable(0, views.GetGPUDescriptorHandleForHeapStart());
            // The same `Look` as the picture shown ([`Composer::record`]): unset, the scene alone would be drawn
            // with an exposure of 0 (black), and with one set, lit unlike the picture frame generation follows.
            let look = look_constants();
            list.SetGraphicsRoot32BitConstants(1, look.len() as u32, look.as_ptr().cast(), 0);
            list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            }]);
            list.DrawInstanced(3, 1, 0, 0);
            list.ResourceBarrier(&[crate::host::transition(
                &texture,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )]);
        }
        Some(texture)
    }
}

/// Leonida: a render target of `size` and `format` on the card for [`Composer::record_scene_only`], made a copy's
/// destination.
fn scene_texture(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut made)? };
    let made = made.ok_or_else(windows::core::Error::empty)?;
    #[cfg(feature = "diagnostics")]
    crate::census::made(&made, "the scene alone of two planes (frame generation's picture without the interface)");
    Ok(made)
}

/// Select a legal float-sampled view of a display plane, preserving a typed
/// resource's format. Typeless resources use the corresponding display type.
pub(crate) fn view(d: &D3D12_RESOURCE_DESC) -> Option<DXGI_FORMAT> {
    if d.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || d.DepthOrArraySize != 1
        || d.SampleDesc.Count != 1
        || d.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
    {
        return None;
    }
    match d.Format.0 {
        9 => Some(DXGI_FORMAT_R16G16B16A16_FLOAT),
        23 => Some(DXGI_FORMAT_R10G10B10A2_UNORM),
        27 => Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        90 => Some(DXGI_FORMAT_B8G8R8A8_UNORM),
        10 | 11 | 13 | 24 | 26 | 28 | 29 | 31 | 67 | 87 | 91 => Some(d.Format),
        _ => None,
    }
}

/// No card needed: the compiler alone.
#[cfg(test)]
mod source_tests {
    use super::*;

    /// The pixel program compiles with the NaN-safe clamp and without it, sharpened or not, and the two clamps
    /// are different code (the bit test is not folded away).
    #[test]
    fn the_composer_compiles_with_and_without_the_nan_clamp() {
        let bytes = |source: &str| {
            let blob = compile_source(source, s!("ps"), s!("ps_5_1")).expect("the composer's pixel program compiles");
            // SAFETY: the blob's own bytes, copied while it lives.
            unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec() }
        };
        for sharpen in [0.0, 0.6] {
            let (with, without) = (bytes(&source(sharpen, true, None)), bytes(&source(sharpen, false, None)));
            assert_ne!(with, without, "the clamp changed nothing at sharpen {sharpen}");
        }
        compile_source(&source(0.6, true, None), s!("vs"), s!("vs_5_1")).expect("the vertex program compiles");
        assert!(source(0.25, true, None).starts_with("#define SHARPEN 0.250\n#define CLEAN 1\n"));
        assert!(source(0.0, false, None).contains("#define CLEAN 0\n"));
    }

    /// The HDR10 entry point compiles (sharpened or not, either clamp), and the SDR program is the one it was:
    /// the HDR source only adds to it.
    #[test]
    fn the_hdr10_composer_compiles_and_leaves_the_sdr_one_alone() {
        for (sharpen, clean) in [(0.0, true), (0.6, true), (0.6, false)] {
            let hdr = pq_source(sharpen, clean, None, 150.0);
            assert!(hdr.starts_with(&source(sharpen, clean, None)));
            assert!(hdr.contains("#define PAPER_WHITE 150.0\n"));
            compile_source(&hdr, s!("ps_pq"), s!("ps_5_1")).expect("the HDR10 pixel program compiles");
            compile_source(&hdr, s!("vs"), s!("vs_5_1")).expect("the vertex program compiles with it");
        }
        assert!(!source(0.6, true, None).contains("ps_pq"), "the SDR source has no HDR code");
        // Leonida (`LEONIDA_FG_HUDLESS_PLANES`): the scene alone compiles in both, and is other code than with the
        // interface over it.
        let bytes = |source: &str, entry: PCSTR| {
            let blob = compile_source(source, entry, s!("ps_5_1")).expect("the scene-alone program compiles");
            // SAFETY: the blob's own bytes, copied while it lives.
            unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec() }
        };
        for (plain, entry) in [(source(0.6, true, None), s!("ps")), (pq_source(0.6, true, None, 150.0), s!("ps_pq"))] {
            let alone = format!("#define SCENE_ONLY 1\n{plain}");
            assert_ne!(bytes(&alone, entry), bytes(&plain, entry), "SCENE_ONLY changed nothing");
        }
        assert!(!pq_for(DXGI_FORMAT_R8G8B8A8_UNORM));
    }

    /// Leonida (`LEONIDA_OUTPUT_ASPECT`, after Darner (TrustNo1/Darner, GPL-3.0-or-later) #143): without a place for
    /// the interface the SDR and HDR10 programs are byte for byte the ones that sample it over the whole picture, as
    /// before; with one (21:9's) both compile and are other code.
    #[test]
    fn the_centred_interface_is_a_variant_and_the_stock_program_stays() {
        let bytes = |source: &str, entry: PCSTR| {
            let blob = compile_source(source, entry, s!("ps_5_1")).expect("the composer's pixel program compiles");
            // SAFETY: the blob's own bytes, copied while it lives.
            unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()).to_vec() }
        };
        // The sample as it was written before OVER_AT.
        let stock = |source: String| source.replace("OVER_AT(v.uv)", "over.SampleLevel(smooth_, v.uv, 0)");
        let place = center_legacy_ui((3840, 2160), (3440, 1440));
        assert!(place.is_some());
        for (sharpen, clean) in [(0.0, true), (0.6, true), (0.6, false)] {
            let plain = source(sharpen, clean, None);
            assert!(!plain.contains("#define OVER_BOX"), "nothing centred unless asked");
            assert_eq!(bytes(&plain, s!("ps")), bytes(&stock(plain.clone()), s!("ps")));
            let centred = source(sharpen, clean, place);
            let head = format!("#define SHARPEN {sharpen:.3}\n#define CLEAN {}\n#define OVER_BOX ", u8::from(clean));
            assert!(centred.starts_with(&head), "{centred:.120}");
            assert_ne!(bytes(&centred, s!("ps")), bytes(&plain, s!("ps")), "the place changed nothing");
            let hdr = pq_source(sharpen, clean, None, 150.0);
            assert_eq!(bytes(&hdr, s!("ps_pq")), bytes(&stock(hdr.clone()), s!("ps_pq")));
            let hdr_centred = pq_source(sharpen, clean, place, 150.0);
            let changed = bytes(&hdr_centred, s!("ps_pq")) != bytes(&hdr, s!("ps_pq"));
            assert!(changed, "the place changed nothing in HDR10");
        }
    }
}

/// Leonida: the scene's exposure and shadow lift (`LEONIDA_EXPOSURE`, `LEONIDA_SHADOW_LIFT`). No card: the switches'
/// reading, the factor, and the programs carrying the `Look` constants where Darner's (TrustNo1/Darner,
/// GPL-3.0-or-later) `exposure_tests` have them.
#[cfg(test)]
mod look_tests {
    use super::*;

    #[test]
    fn exposure_text_is_parsed_and_clamped() {
        for (text, ev) in [
            (None, 0.0),
            (Some(""), 0.0),
            (Some("abc"), 0.0),
            (Some("NaN"), 0.0),
            (Some("inf"), 0.0),
            (Some("0"), 0.0),
            (Some("-1"), -1.0),
            (Some(" 0.5 "), 0.5),
            (Some("+1"), 1.0),
            (Some("1.25"), 1.25),
            (Some("9"), 2.0),
            (Some("-9"), -2.0),
        ] {
            assert_eq!(parse_exposure(text), ev, "{text:?}");
        }
    }

    #[test]
    fn shadow_lift_text_is_parsed_and_clamped() {
        for (text, lift) in [
            (None, 0.0),
            (Some(""), 0.0),
            (Some("lots"), 0.0),
            (Some("NaN"), 0.0),
            (Some("0.15"), 0.15),
            (Some(" 0.3 "), 0.3),
            (Some("1"), 0.3),
            (Some("-0.1"), 0.0),
        ] {
            assert_eq!(parse_shadow_lift(text), lift, "{text:?}");
        }
    }

    #[test]
    fn the_exposure_factor_is_two_to_the_ev_and_one_when_off() {
        assert_eq!(exposure_scale(0.0), 1.0, "off: the scene is the one it was");
        assert_eq!(exposure_scale(1.0), 2.0);
        assert_eq!(exposure_scale(-1.0), 0.5);
        assert_eq!(exposure_scale(2.0), 4.0);
        assert!((exposure_scale(0.5) - std::f32::consts::SQRT_2).abs() < 1e-6);
        // Every value the F1 menu offers is in the switch's bounds.
        for ev in ["-1", "-0.5", "", "0.5", "1"] {
            assert!((-2.0..=2.0).contains(&parse_exposure(Some(ev))));
        }
    }

    /// The shader's `looked` in f32: neutral when off, and the lift leaves bright and saturated pixels as they are.
    #[test]
    fn the_lift_raises_darks_only_and_off_changes_nothing() {
        let looked = |s: [f32; 3], exposure: f32, lift: f32| {
            let s = if exposure != 1.0 { s.map(|c| (c.max(0.0).powf(2.2) * exposure).clamp(0.0, 1.0).powf(1.0 / 2.2)) } else { s };
            let dark = (1.0 - 2.0 * s[0].max(s[1]).max(s[2])).clamp(0.0, 1.0);
            s.map(|c| c + lift * dark * dark)
        };
        for s in [[0.0, 0.0, 0.0], [0.1, 0.2, 0.05], [0.5, 0.5, 0.5], [1.0, 0.0, 0.0]] {
            assert_eq!(looked(s, 1.0, 0.0), s, "off");
            if s.iter().any(|&c| c >= 0.5) {
                assert_eq!(looked(s, 1.0, 0.3), s, "a highlight is left alone");
            }
        }
        assert_eq!(looked([0.0; 3], 1.0, 0.3), [0.3; 3], "black is raised by the whole lift");
        let brighter = looked([0.2; 3], 2.0, 0.0)[0];
        assert!((brighter - (0.2f32.powf(2.2) * 2.0).powf(1.0 / 2.2)).abs() < 1e-6 && brighter > 0.2);
    }

    /// Both programs read the `Look` constants from the root signature's constants and compile with them.
    #[test]
    fn the_programs_carry_the_look() {
        assert!(SOURCE.contains("RootConstants(num32BitConstants=2, b0"));
        assert!(SOURCE.contains("cbuffer Look : register(b0) { float exposure; float shadow_lift; };"));
        assert!(SOURCE.contains("float3 s = looked(sharpened(v.uv));"));
        assert!(PQ_SOURCE.contains("pq_to_linear(clean(s)) * exposure * (1 - a)"));
        assert!(!PQ_SOURCE.contains("looked("), "no shadow lift on an HDR10 scene, as Darner");
        // The descriptor table stays root parameter 0 (what `record` and other passes bind at 0).
        let rs = SOURCE.lines().find(|l| l.starts_with("#define RS")).unwrap();
        assert!(rs.find("DescriptorTable").unwrap() < rs.find("RootConstants").unwrap());
        for sharpen in [0.0, 0.6] {
            compile_source(&source(sharpen, true, None), s!("ps"), s!("ps_5_1")).expect("the SDR program compiles");
            compile_source(&pq_source(sharpen, true, None, 150.0), s!("ps_pq"), s!("ps_5_1"))
                .expect("the HDR10 program compiles");
        }
    }
}

/// Leonida: the place of the 16:9 interface in an output of another shape (`LEONIDA_OUTPUT_ASPECT`). Pure maths, no
/// card. After Darner (TrustNo1/Darner, GPL-3.0-or-later) #143 (its `placement_tests` and draw.rs'
/// `the_frontend_viewport_follows_the_native_output`).
#[cfg(test)]
mod placement_tests {
    use super::{center_legacy_ui, centring_output, parse_size};

    /// Darner's `legacy_ui_is_centered_at_its_original_aspect`, its destination read directly (Mandy's planes have
    /// no source or destination rectangle, so its case of a plane the title placed itself does not apply).
    #[test]
    fn legacy_ui_is_centered_at_its_original_aspect() {
        let overlay = (3840, 2160);
        assert_eq!(center_legacy_ui(overlay, (3840, 1080)), Some([0.25, 0.0, 0.75, 1.0]));
        assert_eq!(center_legacy_ui(overlay, (2560, 1440)), None);
        // Narrower outputs: the full width, centred top to bottom.
        assert_eq!(center_legacy_ui(overlay, (1920, 1440)), Some([0.0, 0.125, 1.0, 0.875]));
        let sixteen_ten = center_legacy_ui(overlay, (2304, 1440)).unwrap();
        assert_eq!([sixteen_ten[0], sixteen_ten[2]], [0.0, 1.0]);
        assert!((sixteen_ten[1] - 72.0 / 1440.0).abs() < 1e-6, "{sixteen_ten:?}");
        assert!((sixteen_ten[3] - 1368.0 / 1440.0).abs() < 1e-6, "{sixteen_ten:?}");
        // A plane that is not 16:9 is left as it is.
        assert_eq!(center_legacy_ui((3840, 1080), (3840, 1080)), None);
        assert_eq!(center_legacy_ui((0, 0), (3440, 1440)), None);
        assert_eq!(center_legacy_ui(overlay, (0, 1440)), None);
    }

    /// Every shape `LEONIDA_OUTPUT_ASPECT` gives (leonida-loader's `output_aspect::for_aspect`): the interface at
    /// 16:9 within a pixel, centred, inside the picture, the full height when wider and the full width when narrower.
    #[test]
    fn each_output_aspect_gets_the_interface_at_16_9() {
        let shapes = [((2304u32, 1440u32), false), ((3440, 1440), true), ((5120, 1440), true), ((1920, 1440), false)];
        for (output, wide) in shapes {
            let [l, t, r, b] = center_legacy_ui((3840, 2160), output).unwrap();
            let (w, h) = ((r - l) * output.0 as f32, (b - t) * output.1 as f32);
            assert!((w * 9.0 - h * 16.0).abs() <= 16.0, "{output:?}: {w}x{h}");
            assert!([l, t, r, b].iter().all(|v| (0.0..=1.0).contains(v)), "{output:?}");
            assert!((l - (1.0 - r)).abs() * output.0 as f32 <= 1.0, "{output:?}");
            assert!((t - (1.0 - b)).abs() * output.1 as f32 <= 1.0, "{output:?}");
            if wide {
                assert_eq!((t, b), (0.0, 1.0), "{output:?}");
            } else {
                assert_eq!((l, r), (0.0, 1.0), "{output:?}");
            }
        }
        // 3440x1440: 440 pixels each side; 5120x1440: a quarter each side.
        assert_eq!(center_legacy_ui((3840, 2160), (3440, 1440)), Some([440.0 / 3440.0, 0.0, 3000.0 / 3440.0, 1.0]));
        assert_eq!(center_legacy_ui((3840, 2160), (5120, 1440)), Some([0.25, 0.0, 0.75, 1.0]));
    }

    /// The output size is read as Darner's `DARNER_NATIVE_OUTPUT` (`the_frontend_viewport_follows_the_native_output`);
    /// no size, or a 16:9 one, centres nothing.
    #[test]
    fn the_output_size_is_read_and_16_9_centres_nothing() {
        assert_eq!(parse_size(Some("3440x1440")), Some((3440, 1440)));
        assert_eq!(parse_size(Some(" 5120X1440 ")), Some((5120, 1440)));
        for bad in ["", "3440", "x1440", "0x1440", "3440x-1", "wide"] {
            assert_eq!(parse_size(Some(bad)), None, "{bad:?}");
        }
        assert_eq!(parse_size(None), None);
        assert_eq!(centring_output(Some("3440x1440")), Some((3440, 1440)));
        assert_eq!(centring_output(Some("1920x1440")), Some((1920, 1440)));
        for off in [None, Some(""), Some("2560x1440"), Some("3840x2160"), Some("wide")] {
            assert_eq!(centring_output(off), None, "{off:?}");
        }
    }
}

#[cfg(all(test, feature = "diagnostics"))]
mod tests {
    use super::*;

    #[test]
    fn composes_scaled_premultiplied_plane_on_gpu() {
        let Some(host) = crate::host::host() else {
            eprintln!("skipping display-plane readback: no D3D12 device");
            return;
        };
        let format = DXGI_FORMAT_R8G8B8A8_UNORM;
        let mut compositor = Composer::new(host, format).unwrap();
        let list = host.new_list().unwrap();
        let texture = |width: u64| -> ID3D12Resource {
            let mut resource = None;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: width,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_DEFAULT,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                        None,
                        &mut resource,
                    )
                    .unwrap()
            };
            resource.unwrap()
        };
        // A half-red base at one resolution. The overlay at output resolution
        // contains transparent, half-opaque green and fully opaque blue pixels.
        let base = texture(1);
        let overlay = texture(3);
        let output = texture(3);
        let target = D3D12_RESOURCE_STATE_RENDER_TARGET;
        let read = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        let cmds = &list.list;
        unsafe {
            cmds.ClearRenderTargetView(host.rtv(Some(&base), None), &[0.5, 0.0, 0.0, 1.0], None);
            let overlay_rtv = host.rtv(Some(&overlay), None);
            let colors = [
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.5, 0.0, 0.5],
                [0.0, 0.0, 1.0, 1.0],
            ];
            for (i, color) in colors.iter().enumerate() {
                let rect = windows::Win32::Foundation::RECT {
                    left: i as i32,
                    right: i as i32 + 1,
                    top: 0,
                    bottom: 1,
                };
                cmds.ClearRenderTargetView(overlay_rtv, color, Some(&[rect]));
            }
            cmds.ResourceBarrier(&[
                crate::host::transition(&base, target, read),
                crate::host::transition(&overlay, target, read),
            ]);
            compositor
                .record(
                    host,
                    0,
                    cmds,
                    [(&base, format), (&overlay, format)],
                    &output,
                    ((0, 0), (3, 1)),
                    None,
                )
                .unwrap();
            cmds.ResourceBarrier(&[crate::host::transition(
                &output,
                target,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let (buffer, footprint) =
                crate::capture::read_back(&host.device, cmds, &output).unwrap();
            list.close();
            host.execute(&[&list]);
            host.device.GetDeviceRemovedReason().unwrap();
            let mut mapped = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut mapped)).unwrap();
            let start = mapped.cast::<u8>().add(footprint.Offset as usize);
            let pixels: [u8; 12] = std::slice::from_raw_parts(start, 12).try_into().unwrap();
            buffer.Unmap(0, None);
            for (actual, expected) in pixels
                .iter()
                .zip([128, 0, 0, 255, 64, 128, 0, 255, 0, 0, 255, 255])
            {
                assert!(
                    actual.abs_diff(expected) <= 1,
                    "unexpected composite {pixels:?}"
                );
            }
            eprintln!("D3D12 display-plane readback RGBA: {pixels:?}");
        }
    }
}
