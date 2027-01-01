//! The display planes of a present, drawn into the window's back buffer.
//!
//! The title hands the display one or two planes with each present
//! (`frame_end`): its back buffer, and, where its video settings ask for a
//! user interface of its own size (its Series S preset does), a second
//! back buffer that its HUD phase draws the whole interface into: start
//! screen, menus, map, HUD (`pass_rphase_hud_postfx_q`; with one plane it
//! draws the interface into a target of its own and lays that over its
//! back buffer itself). Each plane covers the whole screen (the placement
//! it passes is the constant 0, 0, 1, 1) whatever its size, and the
//! console's display lays them over each other.
//!
//! Here the window's back buffer is the screen: every plane is drawn over
//! all of it, stretched if it is of another size, the base plane as it is
//! and each other one, in the order the title gives them, blended over what
//! is there by its alpha. The blend takes the plane's colours as already
//! weighted by its alpha (one, one minus alpha): that is what blending
//! interface elements into a cleared target leaves in it.
//!
//! The base is the first plane, except under an HDR output mode with two
//! planes: there `frame_end` gives the interface first (sRGB, 8 bits) and
//! the scene second (HDR10 colour space, 10 bits), and the scene is the
//! base, the interface blended over it (`queue::base_plane`).
//!
//! Not read in the title: the blend its own one-plane path uses for the
//! same picture.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SOURCE: &str = r#"
Texture2D<float4> plane : register(t0);
SamplerState stretch : register(s0);
cbuffer Params : register(b0) {
    float exposure_mul;
    float paper_white_nits;
    uint flags;
    // Not 0: the interface plane, 16:9, drawn over a wider target: the
    // target's width over the plane's centred 16:9 part (`side_scale`).
    float side_scale;
#if defined(LEONIDA_GRADE)
    // The colour filters (`crate::color`, `Effective::constants`).
    float3 grade_gains;
    float grade_saturation;
    float3 grade_tint;
    float grade_tint_strength;
    float3 grade_luma;
    float grade_contrast;
    float grade_separation;
#endif
};
struct Corner {
    float4 at : SV_Position;
    float2 uv : TEXCOORD0;
};
Corner corner(uint i : SV_VertexID) {
    Corner c;
    c.uv = float2(float(i & 1), float(i >> 1)) * 2.0;
    c.at = float4(c.uv.x * 2.0 - 1.0, 1.0 - c.uv.y * 2.0, 0.0, 1.0);
    return c;
}
float3 pq_to_linear(float3 pq) {
    float3 p = pow(max(pq, 0.0), 1.0 / 78.84375);
    float3 num = max(p - 0.8359375, 0.0);
    float3 den = max(18.8515625 - 18.6875 * p, 1e-6);
    return pow(num / den, 1.0 / 0.1593017578125) * 10000.0;
}
float3 linear_to_pq(float3 nits) {
    float3 y = saturate(nits / 10000.0);
    float3 p = pow(y, 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), 78.84375);
}
float4 texel(Corner c) : SV_Target {
    float2 uv = c.uv;
    if (side_scale != 0.0) {
        uv.x = 0.5 + (uv.x - 0.5) * side_scale;
    }
    float4 col;
    if (uv.x < 0.0 || uv.x > 1.0) {
        // Beside the plane: a screen whose two edges are opaque and black on
        // this row (a menu's or a load's background) goes on to the target's
        // edge in black; anything else (the HUD over the scene) leaves the
        // scene as it is.
        float4 left = plane.SampleLevel(stretch, float2(0.0, uv.y), 0);
        float4 right = plane.SampleLevel(stretch, float2(1.0, uv.y), 0);
        float cover = min(left.a, right.a);
        float light = max(max(left.r, max(left.g, left.b)), max(right.r, max(right.g, right.b)));
        if (cover < 0.9 || light > 0.03) {
            discard;
        }
        col = float4(0.0, 0.0, 0.0, cover);
    } else {
        col = plane.Sample(stretch, uv);
    }
    // flags & 2: SDR UI plane over HDR10 PQ back buffer. The plane holds
    // colours already weighted by alpha: the curve is applied to the colour
    // itself (divided by alpha) and the result weighted again, so a texel of
    // alpha 0 adds nothing, as it adds nothing in SDR.
    if ((flags & 2u) != 0u) {
        float alpha = saturate(col.a);
        float3 own = col.rgb / max(alpha, 1e-6);
        float3 lin709 = pow(saturate(own), 2.2);
        float3 lin2020 = float3(
            0.6274039 * lin709.r + 0.3292830 * lin709.g + 0.0433131 * lin709.b,
            0.0690973 * lin709.r + 0.9195404 * lin709.g + 0.0113623 * lin709.b,
            0.0163914 * lin709.r + 0.0880133 * lin709.g + 0.8955953 * lin709.b
        );
        col.rgb = linear_to_pq(lin2020 * paper_white_nits) * alpha;
        col.a = alpha;
        return col;
    }
#if defined(LEONIDA_GRADE)
    // The first plane with the colour filters (`crate::color`), after the
    // exposure offset, on linear light: under HDR10 in paper whites, the
    // highlights uncut, the contrast a power around the middle grey; in SDR
    // out of the 2.2 power, the contrast an S curve on the encoded value.
    if ((flags & 1u) != 0u) {
        float3 lin = pq_to_linear(col.rgb) * (exposure_mul / paper_white_nits);
        lin = graded(lin, grade_gains, grade_saturation, grade_tint, grade_tint_strength, grade_luma, grade_separation);
        lin = 0.18 * pow(max(lin, 0.0) / 0.18, grade_contrast);
        col.rgb = linear_to_pq(lin * paper_white_nits);
    } else {
        float3 lin = pow(max(col.rgb, 0.0), 2.2) * exposure_mul;
        lin = graded(lin, grade_gains, grade_saturation, grade_tint, grade_tint_strength, grade_luma, grade_separation);
        col.rgb = s_curve(pow(saturate(lin), 1.0 / 2.2), grade_contrast);
    }
    return col;
#else
    if (exposure_mul != 1.0) {
        if ((flags & 1u) != 0u) {
            col.rgb = linear_to_pq(pq_to_linear(col.rgb) * exposure_mul);
        } else {
            float3 lin = pow(max(col.rgb, 0.0), 2.2) * exposure_mul;
            col.rgb = pow(saturate(lin), 1.0 / 2.2);
        }
    }
    return col;
#endif
}
"#;

/// Live exposure offset in EV (`LEONIDA_EXPOSURE`, -2.0 to +2.0, 0.0 = off), stored as f32 bits.
static EXPOSURE_EV: AtomicU32 = AtomicU32::new(0);

/// Sets the live exposure offset in EV (clamped to `-2.0..=2.0`, 0.0 = off).
pub fn ask_exposure(ev: f64) {
    let clamped = if ev.is_finite() { (ev as f32).clamp(-2.0, 2.0) } else { 0.0 };
    EXPOSURE_EV.store(clamped.to_bits(), Ordering::Relaxed);
}

/// Current exposure offset in EV.
pub fn exposure_ev() -> f32 {
    f32::from_bits(EXPOSURE_EV.load(Ordering::Relaxed))
}

/// Whether the first plane is changed on its way to the back buffer: a
/// non-zero exposure offset, or a filter of `crate::color`. It is
/// then drawn through the pass, never copied (`Host::present`,
/// `crate::dlssfg`). A filter counts once its shader is there
/// ([`filters_ready`]).
pub(crate) fn exposure_active() -> bool {
    changes(exposure_ev(), crate::color::active(), || {
        filters_ready(OUTPUT.load(Ordering::Relaxed))
    })
}

/// [`exposure_active`] of its parts: `ready` is asked only while a filter is
/// on.
fn changes(ev: f32, filters: bool, ready: impl FnOnce() -> bool) -> bool {
    ev.abs() > 1e-4 || filters && ready()
}

/// The swap chain's format, as its number; 0 before there is one.
static OUTPUT: AtomicI32 = AtomicI32::new(0);
/// The filters' shaders are wanted whether one is on or not: the settings
/// menu was opened.
static WANTED: AtomicBool = AtomicBool::new(false);
/// The format they were last made for, or are being made for; 0 for none.
static MADE_FOR: AtomicI32 = AtomicI32::new(0);

/// The swap chain has this format from now on (`crate::hdr::apply_swap_chain`:
/// at its making, and when the output goes to HDR10 or back).
pub(crate) fn output_is(format: DXGI_FORMAT) {
    OUTPUT.store(format.0, Ordering::Relaxed);
    if WANTED.load(Ordering::Relaxed) || crate::color::active() {
        make_ahead(format.0);
    }
}

/// The settings menu opens: the shaders its filters draw with are made now,
/// on a thread of their own, for the first press on one to show at once.
pub fn make_ready() {
    WANTED.store(true, Ordering::Relaxed);
    make_ahead(OUTPUT.load(Ordering::Relaxed));
}

/// Whether `format` is another than the last one asked for, kept as that.
fn is_new(format: i32, last: &AtomicI32) -> bool {
    format != 0 && last.swap(format, Ordering::Relaxed) != format
}

/// Makes the shaders that draw the first plane into an output of `format`, on
/// a thread of their own: two compilations and a pipeline each, some tens of
/// milliseconds that no present waits for (with frame generation of ours, the
/// presenting thread is the one that spaces the pictures).
fn make_ahead(format: i32) {
    if !is_new(format, &MADE_FOR) {
        return;
    }
    let work = move || {
        let Some(host) = crate::host::host() else { return };
        let Some(pass) = pass(&host.device) else { return };
        let since = std::time::Instant::now();
        for shader in [Shader::Plain, Shader::Graded, Shader::Finished] {
            pass.pipeline(&host.device, DXGI_FORMAT(format), false, shader);
        }
        tracing::info!(
            format,
            ms = since.elapsed().as_millis() as u64,
            "present planes: the filters' shaders are made"
        );
    };
    if let Err(e) = std::thread::Builder::new().name("leonida-filters".into()).spawn(work) {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(error = %e, "present planes: no thread to make the filters' shaders on, tried again")
        });
        MADE_FOR.store(0, Ordering::Relaxed);
    }
}

/// Whether the shader the filters that are on draw with is there for an
/// output of `format`. Where it is not, it is asked for ([`make_ahead`]) and
/// the picture is shown without them until it is.
fn filters_ready(format: i32) -> bool {
    let shader = Shader::for_grade(Some(&crate::color::Grade::current()));
    let ready = PASS
        .get()
        .and_then(Option::as_ref)
        .is_some_and(|pass| pass.made.has(&(format, false, shader)));
    if !ready {
        make_ahead(format);
    }
    ready
}

/// What is made once and kept by its key.
struct Kept<K, V>(Mutex<Vec<(K, V)>>);

impl<K: PartialEq, V: Clone> Kept<K, V> {
    fn all(&self) -> std::sync::MutexGuard<'_, Vec<(K, V)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn has(&self, key: &K) -> bool {
        self.all().iter().any(|(k, _)| k == key)
    }

    fn get(&self, key: &K) -> Option<V> {
        self.all().iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    /// `key`'s, made by `make` where there is none yet. Nothing is held while
    /// it is made, so whoever asks for another does not wait for it; of two
    /// made at once, the first put away is kept.
    fn or_make(&self, key: K, make: impl FnOnce() -> V) -> V {
        if let Some(kept) = self.get(&key) {
            return kept;
        }
        let made = make();
        let mut all = self.all();
        if let Some((_, first)) = all.iter().find(|(k, _)| *k == key) {
            return first.clone();
        }
        all.push((key, made.clone()));
        made
    }
}

/// Which of the pass's shaders draws a plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shader {
    /// As it is, with the exposure offset.
    Plain,
    /// With the colour filters (`crate::color`).
    Graded,
    /// With the finishing filters too (`crate::finish`).
    Finished,
}

impl Shader {
    /// The one that draws with `grade` (none: no filter is on).
    fn for_grade(grade: Option<&crate::color::Grade>) -> Shader {
        match grade {
            None => Shader::Plain,
            Some(g) if g.finish.is_identity() => Shader::Graded,
            Some(_) => Shader::Finished,
        }
    }

    /// The one to draw with where this one could not be made.
    fn without(self) -> Option<Shader> {
        match self {
            Shader::Finished => Some(Shader::Graded),
            Shader::Graded => Some(Shader::Plain),
            Shader::Plain => None,
        }
    }

    /// Its source: [`SOURCE`] as it is, with the colour filters
    /// (`crate::color::HLSL` ahead of it and `LEONIDA_GRADE`), or with the
    /// finishing filters' pixel shader after that.
    fn source(self) -> std::borrow::Cow<'static, str> {
        let graded = || format!("#define LEONIDA_GRADE 1\n{}{SOURCE}", crate::color::HLSL);
        match self {
            Shader::Plain => SOURCE.into(),
            Shader::Graded => graded().into(),
            Shader::Finished => format!("{}{}", graded(), crate::finish::hlsl()).into(),
        }
    }

    /// Its pixel shader's name in it.
    fn entry(self) -> windows::core::PCSTR {
        use windows::core::s;
        match self {
            Shader::Plain | Shader::Graded => s!("texel"),
            Shader::Finished => s!("finished"),
        }
    }
}

/// The root constants: the four of every draw, then the colour filters'. The
/// finishing filters' are a root parameter of their own.
const CONSTANTS: u32 = 4 + 16;

/// Whether an interface plane was drawn since the first plane last was, and
/// whether one was over the picture before.
static OVER: AtomicBool = AtomicBool::new(false);
static APART: AtomicBool = AtomicBool::new(false);

/// Whether the title gave its interface as a plane of its own over the last
/// picture drawn here: the filters leave it as it is. Else the title drew it
/// into its picture and it is filtered with it.
pub fn interface_apart() -> bool {
    APART.load(Ordering::Relaxed)
}

/// Status string for the F10 settings menu.
pub fn exposure_status() -> String {
    let ev = exposure_ev();
    if ev.abs() <= 1e-4 {
        String::new()
    } else {
        use leonida_core::i18n::{decimal, format};
        let sign_ev = decimal(&format!("{ev:+.2}"));
        let mul = decimal(&format!("{:.2}", ev.exp2()));
        format("status.exposure_active", &[&sign_ev, &mul])
    }
}

/// Views of planes, in a heap of ours used as a ring: a view lasts until
/// its list has run, and a present records one for each plane it draws.
const VIEWS: u32 = 64;

/// What the planes are drawn with: the heap of their views, the root
/// signature, and a pipeline for each back buffer format, blending or not,
/// with each of its shaders (`None`: the host refused).
struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
    root: ID3D12RootSignature,
    made: Kept<(i32, bool, Shader), Option<ID3D12PipelineState>>,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

static PASS: OnceLock<Option<Pass>> = OnceLock::new();

fn pass(device: &ID3D12Device) -> Option<&'static Pass> {
    PASS.get_or_init(|| match Pass::new(device) {
        Ok(pass) => Some(pass),
        Err(e) => {
            tracing::warn!(error = %e, "present planes: nothing to draw them with, only the first is shown, if it has the window's size");
            None
        }
    })
    .as_ref()
}

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: CONSTANTS,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 1,
                        RegisterSpace: 0,
                        Num32BitValues: crate::finish::CONSTANTS as u32,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            ..Default::default()
        };
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        // SAFETY: the description points at the live parameter, range and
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
                made: Kept(Mutex::default()),
            })
        }
    }

    /// The pipeline that draws into a target of `format`, blending over it
    /// (`blend`) or not, with `shader`.
    fn pipeline(&self, device: &ID3D12Device, format: DXGI_FORMAT, blend: bool, shader: Shader) -> Option<ID3D12PipelineState> {
        self.made.or_make((format.0, blend, shader), || match self.make(device, format, blend, shader) {
            Ok(pipeline) => Some(pipeline),
            Err(e) if shader != Shader::Plain => {
                tracing::warn!(error = %e, format = format.0, ?shader, "present planes: no pipeline with these filters, the picture is drawn without them");
                None
            }
            Err(e) => {
                tracing::warn!(error = %e, format = format.0, blend, "present planes: no pipeline to draw one, it is not shown");
                None
            }
        })
    }

    fn make(
        &self,
        device: &ID3D12Device,
        format: DXGI_FORMAT,
        blend: bool,
        shader: Shader,
    ) -> windows::core::Result<ID3D12PipelineState> {
        use windows::core::s;
        let source = shader.source();
        let vs = crate::host::compile(&source, s!("corner"), s!("vs_5_1"))?;
        let ps = crate::host::compile(&source, shader.entry(), s!("ps_5_1"))?;
        let code = |bytes: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() };
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: blend.into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut targets = [DXGI_FORMAT_UNKNOWN; 8];
        targets[0] = format;
        // SAFETY: the description points at live data through the call.
        unsafe {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&self.root),
                VS: code(&vs[..]),
                PS: code(&ps[..]),
                BlendState: blending,
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID,
                    CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: true.into(),
                    ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                NumRenderTargets: 1,
                RTVFormats: targets,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            device.CreateGraphicsPipelineState(&desc)
        }
    }
}

/// Records into `list`, a list of the layer's own, the draw of `plane`
/// over all of `back`: `back` a render target of `size` and `format`,
/// `plane` readable by pixel shaders and viewed as `viewed`; blended over
/// what `back` holds (`blend`) or in place of it. The draw sets the list's
/// descriptor heap, root signature, pipeline, target, viewport, scissor
/// and topology and puts none of them back. False if nothing was drawn.
/// Computes an aspect-preserving viewport inside `buf` (`[buf_w, buf_h]`) for a window
/// client size `win` (`[win_w, win_h]`) so DWM's stretch onto 16:10 (`1920x1200`),
/// 21:9 (`3440x1440`), or 32:9 (`5120x1440`) monitors produces unstretched square pixels
/// with black letterbox/pillarbox bars (Issue #22). Returns `None` when the aspect ratio
/// already matches within 1% (all 16:9 monitors) or when `LEONIDA_STRETCH=1` is set.
fn aspect_viewport_for(buf: [u32; 2], win: [u32; 2]) -> Option<D3D12_VIEWPORT> {
    if buf[0] == 0 || buf[1] == 0 || win[0] == 0 || win[1] == 0 {
        return None;
    }
    let buf_ar = buf[0] as f32 / buf[1] as f32;
    let win_ar = win[0] as f32 / win[1] as f32;
    if (win_ar - buf_ar).abs() / buf_ar < 0.01 {
        return None;
    }
    let (bw, bh) = (buf[0] as f32, buf[1] as f32);
    let (x, y, w, h) = if win_ar < buf_ar {
        // Taller monitor (e.g. 1920x1200 16:10): letterbox top & bottom.
        let h = bh * (win_ar / buf_ar);
        (0.0, (bh - h) * 0.5, bw, h)
    } else {
        // Wider monitor (e.g. 3440x1440 21:9, 5120x1440 32:9): pillarbox left & right.
        let w = bw * (buf_ar / win_ar);
        ((bw - w) * 0.5, 0.0, w, bh)
    };
    Some(D3D12_VIEWPORT {
        TopLeftX: x,
        TopLeftY: y,
        Width: w,
        Height: h,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    })
}

pub(crate) fn aspect_viewport(buf: [u32; 2]) -> Option<D3D12_VIEWPORT> {
    // (Asked at every present, as the window's size is: F1 changes it in play.)
    static STRETCH: leonida_core::live::Live =
        leonida_core::live::Live::new(|| u32::from(std::env::var("LEONIDA_STRETCH").is_ok_and(|v| v.trim() == "1")));
    if STRETCH.is_on() {
        return None;
    }
    let win = crate::host::shown_client_size()?;
    aspect_viewport_for(buf, win)
}

/// For a 16:9 interface plane drawn over a target of `size`: the target's
/// width over the plane's centred 16:9 part where the target is wider (the
/// shader's `side_scale`, which draws the plane over the whole width and
/// the sides from its edges); 0 for a target of 16:9 or narrower, where the
/// plane covers the target as before.
fn side_scale_for(size: [u32; 2]) -> f32 {
    if size[0] == 0 || size[1] == 0 || u64::from(size[0]) * 9 <= u64::from(size[1]) * 16 {
        return 0.0;
    }
    size[0] as f32 * 9.0 / (size[1] as f32 * 16.0)
}

/// `LEONIDA_INTERFACE_SIDE_BARS`: on unless `0` (also `off`, `false`, `no`).
/// Off, the interface plane of an ultrawide output is drawn into its centred
/// 16:9 part only, and a menu's black background leaves the scene showing
/// on both sides.
fn side_bars_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let (on, set) = crate::perf_flags::default_on("LEONIDA_INTERFACE_SIDE_BARS");
        tracing::info!(
            on,
            source = crate::perf_flags::source(set),
            "present planes: a menu's black background goes on beside the 16:9 interface on an ultrawide output (LEONIDA_INTERFACE_SIDE_BARS)"
        );
        on
    })
}

static SIDE_DRAWS: AtomicU64 = AtomicU64::new(0);
static SIDE_SAID_AT: AtomicU64 = AtomicU64::new(0);

/// An interface plane was drawn over the whole width ([`side_scale_for`]):
/// counted, and said at most once a minute with the count since the last line.
fn side_bars_drawn() {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let drawn = SIDE_DRAWS.fetch_add(1, Ordering::Relaxed) + 1;
    // From 1: 0 stands for never said.
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
    let last = SIDE_SAID_AT.load(Ordering::Relaxed);
    if said_now(last, now) && SIDE_SAID_AT.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        SIDE_DRAWS.fetch_sub(drawn, Ordering::Relaxed);
        tracing::info!(
            drawn,
            "present planes: interface drawn over the ultrawide output's whole width, a menu's black background on the sides (LEONIDA_INTERFACE_SIDE_BARS=0 turns this off)"
        );
    }
}

/// Whether a line last said at second `last` (0: never) is said again at
/// second `now`: the first time, then at most once a minute.
fn said_now(last: u64, now: u64) -> bool {
    last == 0 || now.saturating_sub(last) >= 60
}

pub(crate) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    plane: &ID3D12Resource,
    viewed: DXGI_FORMAT,
    blend: bool,
) -> bool {
    record_framed(host, list, back, size, format, plane, viewed, blend, aspect_viewport(size))
}

/// [`record`] with the frame given: the part of `back` the planes are drawn
/// in, black around it, or None for the whole of it (a picture of our own,
/// which no window stretches).
pub(crate) fn record_framed(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    size: [u32; 2],
    format: DXGI_FORMAT,
    plane: &ID3D12Resource,
    viewed: DXGI_FORMAT,
    blend: bool,
    window_viewport: Option<D3D12_VIEWPORT>,
) -> bool {
    let Some(pass) = pass(&host.device) else { return false };
    if blend {
        OVER.store(true, Ordering::Relaxed);
    } else {
        APART.store(OVER.swap(false, Ordering::Relaxed), Ordering::Relaxed);
    }
    let hdr = crate::hdr::hdr_active();
    let mut vp = window_viewport.unwrap_or(D3D12_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: size[0] as f32,
        Height: size[1] as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    });
    let mut side_scale = 0.0f32;
    if blend && !crate::hud_layout::active() && leonida_core::NATIVE_OUTPUT.get() == Some(&(size[0], size[1])) {
        // SAFETY: a live resource.
        let source = unsafe { plane.GetDesc() };
        if source.Height > 0 && source.Width * 9 == u64::from(source.Height) * 16 {
            side_scale = if side_bars_on() { side_scale_for(size) } else { 0.0 };
            if side_scale == 0.0 {
                let width = vp.Width * (size[1] as f32 * 16.0 / 9.0) / size[0] as f32;
                vp.TopLeftX += (vp.Width - width) * 0.5;
                vp.Width = width;
            } else {
                side_bars_drawn();
            }
        }
    }
    let draw = Draw {
        size,
        format,
        viewed,
        blend,
        // The filters, on the first plane alone, once their shader is there.
        grade: (!blend)
            .then(crate::color::Grade::current)
            .filter(|g| !g.is_identity() && filters_ready(format.0)),
        exposure: if blend { 1.0 } else { exposure_ev().exp2() },
        paper_white: crate::hdr::paper_white(),
        hdr,
        viewport: vp,
        side_scale,
        clear: !blend && window_viewport.is_some(),
        seed: crate::finish::seed_now(),
    };
    pass.draw(&host.device, list, host.rtv(0, Some(back), None), plane, &draw)
}

/// How a plane is drawn ([`Pass::draw`]).
struct Draw {
    /// The target's.
    size: [u32; 2],
    format: DXGI_FORMAT,
    /// The format the plane is read in.
    viewed: DXGI_FORMAT,
    /// Blended over what the target holds, or in place of it.
    blend: bool,
    /// The filters that are on.
    grade: Option<crate::color::Grade>,
    exposure: f32,
    paper_white: f32,
    hdr: bool,
    viewport: D3D12_VIEWPORT,
    side_scale: f32,
    /// The target is black where the plane does not cover it.
    clear: bool,
    /// The grain's pattern.
    seed: u32,
}

impl Pass {
    /// Records the draw of `plane` into `target`. False if nothing was drawn.
    fn draw(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        target: D3D12_CPU_DESCRIPTOR_HANDLE,
        plane: &ID3D12Resource,
        d: &Draw,
    ) -> bool {
        // The pipeline with the filters, or the one without them where it
        // could not be made.
        let mut shader = Shader::for_grade(d.grade.as_ref());
        let pipeline = loop {
            if let Some(pipeline) = self.pipeline(device, d.format, d.blend, shader) {
                break pipeline;
            }
            match shader.without() {
                Some(next) => shader = next,
                None => return false,
            }
        };
        let slot = self.next.fetch_add(1, Ordering::Relaxed) % VIEWS;
        let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: d.viewed,
            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, ..Default::default() },
            },
        };
        let cpu = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.cpu + (slot * self.step) as usize };
        let gpu = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.gpu + u64::from(slot * self.step) };
        // SAFETY: an open list; a slot of our heap; live resources and objects
        // (the pass's own live as long as it).
        unsafe {
            device.CreateShaderResourceView(plane, Some(&view), cpu);
            crate::shows::wrote(cpu, Some(plane), "as a pass's view of a plane");
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&pipeline);
            list.SetGraphicsRootDescriptorTable(0, gpu);
            let flags: u32 = if d.hdr && d.blend {
                2
            } else if d.hdr {
                1
            } else {
                0
            };
            let constants = [d.exposure.to_bits(), d.paper_white.to_bits(), flags, d.side_scale.to_bits()];
            list.SetGraphicsRoot32BitConstants(1, constants.len() as u32, constants.as_ptr().cast(), 0);
            if let Some(grade) = d.grade.as_ref().filter(|_| shader != Shader::Plain) {
                let filters = grade.effective(d.hdr).constants();
                list.SetGraphicsRoot32BitConstants(1, filters.len() as u32, filters.as_ptr().cast(), constants.len() as u32);
                if shader == Shader::Finished {
                    let read = plane.GetDesc();
                    let frame = crate::finish::Frame {
                        plane: [read.Width as u32, read.Height],
                        shown: [d.viewport.Width, d.viewport.Height],
                        hdr: d.hdr,
                        paper_white: d.paper_white,
                        seed: d.seed,
                    };
                    let finish = grade.finish.effective(&frame).constants();
                    list.SetGraphicsRoot32BitConstants(2, finish.len() as u32, finish.as_ptr().cast(), 0);
                }
            }
            if d.clear {
                list.ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0], None);
            }
            list.OMSetRenderTargets(1, Some(&target), false, None);
            list.RSSetViewports(&[d.viewport]);
            list.RSSetScissorRects(&[RECT { left: 0, top: 0, right: d.size[0] as i32, bottom: d.size[1] as i32 }]);
            list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY(4));
            list.DrawInstanced(3, 1, 0, 0);
        }
        true
    }
}

#[cfg(test)]
mod drawn;

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader's SDR-interface-over-PQ texel (`flags & 2`), on the CPU
    /// for one channel (grey, so the gamut matrix's rows sum to one).
    fn ui_over_pq(premultiplied: f32, alpha: f32, paper_white: f32) -> f32 {
        let pq = |nits: f32| {
            let p = (nits / 10000.0).clamp(0.0, 1.0).powf(0.159_301_76);
            ((0.835_937_5 + 18.851_563 * p) / (1.0 + 18.6875 * p)).powf(78.843_75)
        };
        let alpha = alpha.clamp(0.0, 1.0);
        let own = premultiplied / alpha.max(1e-6);
        pq(own.clamp(0.0, 1.0).powf(2.2) * paper_white) * alpha
    }

    #[test]
    fn interface_texels_add_in_pq_by_their_alpha() {
        // Alpha 0 adds nothing, whatever colour the texel holds.
        assert_eq!(ui_over_pq(1.0, 0.0, 200.0), 0.0);
        assert_eq!(ui_over_pq(0.3, 0.0, 200.0), 0.0);
        // Opaque: the colour's own PQ value.
        let white = ui_over_pq(1.0, 1.0, 200.0);
        assert!((white - 0.58).abs() < 0.01, "{white}");
        // Half-covered white is half of white's PQ value (the blend's job),
        // not the PQ value of a darker grey, which is brighter.
        assert!((ui_over_pq(0.5, 0.5, 200.0) - white * 0.5).abs() < 1e-5);
        assert!(ui_over_pq(0.5, 0.5, 200.0) < ui_over_pq(0.5, 1.0, 200.0));
    }

    #[test]
    fn the_shader_weights_the_interface_again_by_its_alpha() {
        assert!(SOURCE.contains("col.rgb / max(alpha, 1e-6)"));
        assert!(SOURCE.contains("linear_to_pq(lin2020 * paper_white_nits) * alpha"));
    }

    #[test]
    fn the_side_scale_widens_only_past_16_9() {
        assert_eq!(side_scale_for([5120, 1440]), 2.0);
        assert!((side_scale_for([3440, 1440]) - 3440.0 / 2560.0).abs() < 1e-6);
        assert_eq!(side_scale_for([3840, 2160]), 0.0);
        assert_eq!(side_scale_for([2560, 1440]), 0.0);
        assert_eq!(side_scale_for([1920, 1200]), 0.0);
        assert_eq!(side_scale_for([0, 1440]), 0.0);
        assert_eq!(side_scale_for([5120, 0]), 0.0);
    }

    /// The shader's mapping of the target's u to the plane's, on the CPU.
    fn plane_u(target_u: f32, side_scale: f32) -> f32 {
        if side_scale == 0.0 { target_u } else { 0.5 + (target_u - 0.5) * side_scale }
    }

    #[test]
    fn the_plane_lands_where_the_narrowed_viewport_put_it() {
        // 5120x1440: the old viewport was x 1280..3840; the plane's edges land there.
        let scale = side_scale_for([5120, 1440]);
        assert!((plane_u(1280.0 / 5120.0, scale) - 0.0).abs() < 1e-6);
        assert!((plane_u(3840.0 / 5120.0, scale) - 1.0).abs() < 1e-6);
        assert!((plane_u(0.5, scale) - 0.5).abs() < 1e-6);
        // 3440x1440: 440..3000.
        let scale = side_scale_for([3440, 1440]);
        assert!((plane_u(440.0 / 3440.0, scale) - 0.0).abs() < 1e-6);
        assert!((plane_u(3000.0 / 3440.0, scale) - 1.0).abs() < 1e-5);
        // The target's edges are outside the plane: the sides.
        assert!(plane_u(0.0, scale) < 0.0 && plane_u(1.0, scale) > 1.0);
    }

    #[test]
    fn the_side_line_is_said_first_then_once_a_minute() {
        assert!(said_now(0, 1));
        assert!(!said_now(10, 69));
        assert!(said_now(10, 70));
    }

    #[test]
    fn the_shader_reads_the_side_scale_and_fills_only_dark_opaque_sides() {
        assert!(SOURCE.contains("float side_scale;"));
        assert!(SOURCE.contains("uv.x = 0.5 + (uv.x - 0.5) * side_scale;"));
        assert!(SOURCE.contains("if (cover < 0.9 || light > 0.03)"));
        use windows::core::s;
        assert!(crate::host::compile(SOURCE, s!("corner"), s!("vs_5_1")).is_ok());
        assert!(crate::host::compile(SOURCE, s!("texel"), s!("ps_5_1")).is_ok());
    }

    #[test]
    fn without_the_filters_the_source_is_the_one_it_was_and_each_compiles() {
        assert_eq!(Shader::Plain.source(), SOURCE, "the pass without the filters runs the source unchanged");
        assert!(!Shader::Plain.source().contains("#define LEONIDA_GRADE"));
        let graded = Shader::Graded.source();
        assert!(graded.starts_with("#define LEONIDA_GRADE 1\n"));
        assert!(graded.contains("float3 graded("));
        assert!(!graded.contains("finished"));
        // To the letter what drew the picture before the finishing filters
        // were there (FNV-1a of the two texts then).
        let print = |text: &str| {
            text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
        };
        assert_eq!(print(&Shader::Plain.source()), 0xa56a_39ad_c46c_1f6b, "the shader without filters is another");
        assert_eq!(print(&graded), 0x75c3_53f9_ff8b_0583, "the colour filters' shader is another");
        assert!(Shader::Finished.source().starts_with(&*graded));
        use windows::core::s;
        for shader in [Shader::Plain, Shader::Graded, Shader::Finished] {
            let text = shader.source();
            assert!(crate::host::compile(&text, s!("corner"), s!("vs_5_1")).is_ok(), "{shader:?}");
            if let Err(e) = crate::host::compile(&text, shader.entry(), s!("ps_5_1")) {
                panic!("{shader:?}: {e}");
            }
        }
        // The filters' sixteen constants follow the draw's four; a root
        // signature holds 64 with the plane's table.
        assert_eq!(CONSTANTS, 20);
        assert!(1 + CONSTANTS as usize + crate::finish::CONSTANTS <= 64);
    }

    #[test]
    fn a_picture_is_drawn_through_the_shader_its_filters_need_and_no_more() {
        use crate::color::Grade;
        use crate::finish::Finish;
        assert_eq!(Shader::for_grade(None), Shader::Plain);
        let colours = Grade { saturation: 1.2, ..Grade::default() };
        assert_eq!(Shader::for_grade(Some(&colours)), Shader::Graded);
        // The two hues alone are no filter.
        let hues = Finish { shadow_hue: 10.0, light_hue: 90.0, ..Finish::default() };
        assert_eq!(Shader::for_grade(Some(&Grade { finish: hues, ..colours })), Shader::Graded);
        let grain = Finish { grain: 0.2, ..Finish::default() };
        assert_eq!(Shader::for_grade(Some(&Grade { finish: grain, ..Grade::default() })), Shader::Finished);
        assert_eq!(Shader::Finished.without(), Some(Shader::Graded));
        assert_eq!(Shader::Graded.without(), Some(Shader::Plain));
        assert_eq!(Shader::Plain.without(), None);
    }

    /// With no filter on nothing asks for their shader; with one on the
    /// picture is copied as before until it is there.
    #[test]
    fn a_picture_is_shown_without_its_filters_until_their_shader_is_there() {
        assert!(!changes(0.0, false, || panic!("asked with no filter on")));
        assert!(!changes(0.0, true, || false));
        assert!(changes(0.0, true, || true));
        assert!(changes(-0.5, false, || panic!("asked for the exposure offset")));
    }

    #[test]
    fn the_filters_shaders_are_made_once_a_format() {
        let last = AtomicI32::new(0);
        let (sdr, hdr) = (DXGI_FORMAT_R8G8B8A8_UNORM.0, DXGI_FORMAT_R10G10B10A2_UNORM.0);
        assert!(!is_new(0, &last), "no swap chain yet");
        assert!(is_new(sdr, &last) && !is_new(sdr, &last));
        assert!(is_new(hdr, &last) && !is_new(hdr, &last), "HDR turned on");
        assert!(is_new(sdr, &last), "and off again: found, or made if it was let go");
    }

    /// The thread that presents looks for a pipeline while another makes one.
    #[test]
    fn nothing_is_held_while_a_pipeline_is_made() {
        let kept = Kept(Mutex::default());
        let made = kept.or_make("filters", || {
            assert!(kept.0.try_lock().is_ok(), "the lock is held while it is made");
            assert_eq!((kept.has(&"filters"), kept.or_make("plain", || 1)), (false, 1));
            // Another thread made the same meanwhile and was first.
            kept.or_make("filters", || 7);
            8
        });
        assert_eq!((made, kept.get(&"filters")), (7, Some(7)));
        assert_eq!(kept.or_make("filters", || panic!("made twice")), 7);
        assert_eq!(kept.all().len(), 2);
    }

    #[test]
    fn the_filters_alone_turn_the_copy_into_a_draw() {
        // At the defaults nothing asks for the draw: the first plane is
        // copied as before.
        assert!(!crate::color::active());
        assert!(!exposure_active());
    }

    #[test]
    fn aspect_viewport_matches_16_9_and_letterboxes_16_10_and_21_9() {
        assert!(aspect_viewport_for([3840, 2160], [1920, 1080]).is_none());
        assert!(aspect_viewport_for([3840, 2160], [2560, 1440]).is_none());
        // 1920x1200 (16:10): letterboxed vertically so displayed image is 1920x1080
        let vp = aspect_viewport_for([3840, 2160], [1920, 1200]).unwrap();
        assert_eq!(vp.TopLeftX, 0.0);
        assert!((vp.Height - 1944.0).abs() < 0.5);
        assert!((vp.TopLeftY - 108.0).abs() < 0.5);
        // 3440x1440 (21:9): pillarboxed horizontally so displayed image is 2560x1440
        let uw = aspect_viewport_for([3840, 2160], [3440, 1440]).unwrap();
        assert_eq!(uw.TopLeftY, 0.0);
        assert!((uw.Width - 2857.67).abs() < 1.0);
    }
}
