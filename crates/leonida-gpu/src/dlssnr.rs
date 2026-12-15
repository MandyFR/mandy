//! NVIDIA DLSS Neural Rendering (DLSS 5, `nvngx_dlssnr.dll`) over the
//! picture DLSS just upscaled. Off unless the settings menu or
//! `LEONIDA_DLSS_NR=1` turns it on; both it and its strengths may change while
//! the title runs.
//!
//! NGX feature 18, made and evaluated through the same core as super
//! sampling (`crate::dlss`). NVIDIA publishes no header for it: the feature's
//! number and the `DLSSNR.*` parameters were read from the DLL's own strings
//! and from what a third-party ReShade add-on gives it. NGX loads a DLL that
//! NVIDIA signed and no other. The DLL is NVIDIA's and is not distributed
//! here: NGX looks for it in `LEONIDA_DLSS_NR_DIR`, else where it looks for
//! `nvngx_dlss.dll`. Its network runs on GeForce RTX 50 cards only: on
//! another card, or without the DLL, the feature is not asked for
//! ([`lacks`]).
//!
//! # The passes ([`record`])
//!
//! The network takes a picture as a screen shows it, 0 to 1 and gamma
//! encoded. DLSS's output is the title's linear HDR colour, far above 1 in
//! the light: given as it is, it came back as coloured blocks. So:
//!
//! 1. `encode`: the output, tone mapped by its largest channel (hues stay)
//!    and gamma encoded, into `shown`;
//! 2. the network, from `shown` into `reworked`;
//! 3. `decode`: the output times what the network changed (`reworked` over
//!    `shown`, both linear again), clamped. Black stays black.
//!
//! Without the context's FFX_HDR the output is already such a picture: it is
//! copied as it is, and what the network made of it is written back.
//!
//! Both pictures of ours are at the output's size and rest in the unordered
//! access state. The output stays in the unordered access layout the title
//! hands it in. Root signature, pipelines and heap are ours: the title's next
//! draw or dispatch sets its own again (`crate::draw::State::after_foreign`).
//!
//! A failure (no DLL, a driver without the feature, the host's objects) is
//! said once and gives the feature up for the run: the picture stays as DLSS
//! made it.

use std::ffi::{CStr, CString, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use crate::dlss::{Map, Ngx, Params, result_text, succeeded};
use crate::host::HostList;

const NGX_FEATURE_NEURAL_RENDERING: i32 = 18;
/// What the network's pictures are made in.
const PICTURE: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
const WRITTEN: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
const READ: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;

/// Asked for: [`UNSET`] until the settings say ([`ask`]), then 0 or 1.
static ASKED: AtomicU32 = AtomicU32::new(UNSET);
const UNSET: u32 = u32::MAX;

/// Neural rendering on or off, taken at the next frame (the settings menu;
/// `LEONIDA_DLSS_NR` wins over the settings file there).
pub fn ask(on: bool) {
    ASKED.store(u32::from(on), Relaxed);
}

/// As the settings say; before they do, `LEONIDA_DLSS_NR=1`.
pub(crate) fn asked() -> bool {
    match ASKED.load(Relaxed) {
        UNSET => {
            let on = std::env::var("LEONIDA_DLSS_NR").is_ok_and(|v| v.trim() == "1");
            // (An answer of the settings' meanwhile stands.)
            let _ = ASKED.compare_exchange(UNSET, u32::from(on), Relaxed, Relaxed);
            ASKED.load(Relaxed) == 1
        }
        v => v == 1,
    }
}

/// The folder NGX also looks for the DLL in (`LEONIDA_DLSS_NR_DIR`), whether
/// or not neural rendering is on yet: NGX takes its folders once, at its
/// init, and the menu may turn it on later.
pub(crate) fn folder() -> Option<String> {
    std::env::var("LEONIDA_DLSS_NR_DIR").ok().filter(|d| !d.trim().is_empty())
}

/// The strengths' places in [`STRENGTHS`], for [`ask_strength`].
pub const INTENSITY: usize = 0;
/// Light and colour, overall and locally.
pub const TONE: usize = 1;
/// Surfaces and fine detail.
pub const STRUCTURE: usize = 2;
pub const SKIN: usize = 3;

/// Each strength's variable and what it is where nothing is set.
const STRENGTHS: [(&str, f32); 4] = [
    ("LEONIDA_DLSS_NR_INTENSITY", 1.0),
    ("LEONIDA_DLSS_NR_TONE", 0.5),
    ("LEONIDA_DLSS_NR_STRUCTURE", 0.5),
    ("LEONIDA_DLSS_NR_SKIN", 0.5),
];

/// How strongly the network changes the picture, 0 to 1 each.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// By [`INTENSITY`], [`TONE`], [`STRUCTURE`] and [`SKIN`].
    strengths: [f32; 4],
    /// `LEONIDA_DLSS_NR_STYLE`: one of NVIDIA's three; none: the DLL's own.
    style: Option<u32>,
}

impl Look {
    /// From the variables' values (`value`, by name). The strengths are
    /// always given: the DLL's own are 0, with which it changes nothing.
    fn read(value: impl Fn(&str) -> Option<String>) -> Look {
        Look {
            strengths: STRENGTHS.map(|(name, default)| {
                value(name)
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .map_or(default, |v| v.clamp(0.0, 1.0))
            }),
            style: value("LEONIDA_DLSS_NR_STYLE").and_then(|v| v.trim().parse().ok()).filter(|v| *v < 3),
        }
    }

    /// Strength `which` as asked; none, or no number: its default.
    fn set(&mut self, which: usize, value: Option<f32>) {
        self.strengths[which] =
            value.filter(|v| v.is_finite()).map_or(STRENGTHS[which].1, |v| v.clamp(0.0, 1.0));
    }
}

/// The look the next evaluation takes: the variables' until the settings
/// change it.
static LOOK: Mutex<Option<Look>> = Mutex::new(None);

fn with_look<T>(f: impl FnOnce(&mut Look) -> T) -> T {
    let mut held = LOOK.lock().unwrap_or_else(|e| e.into_inner());
    f(held.get_or_insert_with(|| Look::read(|name| std::env::var(name).ok())))
}

fn look() -> Look {
    with_look(|l| *l)
}

/// Strength `which` ([`INTENSITY`]..[`SKIN`]), 0 to 1, from the next frame
/// on; none: its default.
pub fn ask_strength(which: usize, value: Option<f32>) {
    with_look(|l| l.set(which, value));
}

/// One of NVIDIA's three looks, 0 to 2; none: the DLL's own.
pub fn ask_style(style: Option<u32>) {
    let style = style.filter(|v| *v < 3);
    if with_look(|l| std::mem::replace(&mut l.style, style)) != style && style.is_none() {
        // The feature's map keeps the style it was last given: made again,
        // it starts from the DLL's own.
        REMAKE.store(true, Relaxed);
    }
}

/// The feature is made again at the next evaluation.
static REMAKE: AtomicBool = AtomicBool::new(false);

/// How neural rendering stands, for the F3 pill and panel and the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Now {
    Off,
    /// The last upscaled frame went through the network.
    Running,
    /// On, and no frame has gone through it: DLSS does not upscale, or not yet.
    Waiting,
    /// On, and given up for this run.
    Failed,
}

/// What this run lacks for neural rendering, whatever is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lacks {
    /// A GeForce RTX 50 card.
    Card,
    /// NVIDIA's DLL, in none of the folders NGX was given.
    Dll,
}

const DLL: &str = "nvngx_dlssnr.dll";

/// Looked up once there is a host: NGX's folders do not change in a run.
fn lacks() -> Option<Lacks> {
    static LACKS: OnceLock<Option<Lacks>> = OnceLock::new();
    if let Some(known) = LACKS.get() {
        return *known;
    }
    let host = crate::host::host()?;
    *LACKS.get_or_init(|| {
        let own = std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf));
        let folders = [folder(), crate::dlss::model_folder()].into_iter().flatten().map(Into::into);
        let blackwell = host.is_nvidia_blackwell();
        let card = blackwell || any_card();
        if card && !blackwell {
            tracing::warn!(
                "DLSS NR: LEONIDA_DLSS_NR_ANY_CARD=1 asks for neural rendering on a card that is not a GeForce RTX 50; \
                 NVIDIA made it for those: NGX may refuse it (then it is given up and the log says why) or it may cost much more"
            );
        }
        let lacks = lacks_of(card, own.into_iter().chain(folders));
        if lacks == Some(Lacks::Dll) && folder().is_some() {
            tracing::warn!("DLSS NR: no {DLL} in LEONIDA_DLSS_NR_DIR or where nvngx_dlss.dll is looked for");
        }
        lacks
    })
}

/// `LEONIDA_DLSS_NR_ANY_CARD=1`: neural rendering is asked for on any card,
/// not only a GeForce RTX 50 one. Whether NGX takes it is NGX's to say.
fn any_card() -> bool {
    any_card_of(std::env::var("LEONIDA_DLSS_NR_ANY_CARD").ok().as_deref())
}

fn any_card_of(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "on" | "true"))
}

fn lacks_of(card: bool, mut folders: impl Iterator<Item = std::path::PathBuf>) -> Option<Lacks> {
    if !card {
        Some(Lacks::Card)
    } else if folders.any(|f| f.join(DLL).is_file()) {
        None
    } else {
        Some(Lacks::Dll)
    }
}

/// For the settings menu: why neural rendering cannot be turned on in this
/// run; none where it can (or before the card is known).
pub fn missing() -> Option<&'static str> {
    lacks().map(|l| {
        leonida_core::i18n::text(match l {
            Lacks::Card => "status.neural_needs_card",
            Lacks::Dll => "status.neural_no_dll",
        })
    })
}

/// DLSS is the upscaler that answers ([`now`] asks nothing else of it).
pub(crate) fn now(dlss_answers: bool) -> Now {
    now_of(asked(), GIVEN_UP.get().is_some() || lacks().is_some(), dlss_answers && LIVE.load(Relaxed) != 0)
}

fn now_of(asked: bool, given_up: bool, live: bool) -> Now {
    match (asked, given_up, live) {
        (false, ..) => Now::Off,
        (_, true, _) => Now::Failed,
        (_, _, true) => Now::Running,
        _ => Now::Waiting,
    }
}

/// 1 while the feature lives and its last evaluation was recorded.
static LIVE: AtomicU32 = AtomicU32::new(0);

/// For the settings menu: whether it runs, or why not.
pub fn status() -> String {
    use leonida_core::i18n::{format, text};
    // Said while it is off too: on is not offered then.
    if let Some(why) = missing() {
        return why.to_owned();
    }
    match now(crate::dlss::upscaler() == crate::dlss::DLSS) {
        Now::Off => text("status.neural_off").to_owned(),
        Now::Running => text("status.neural_active").to_owned(),
        Now::Waiting if crate::dlss::upscaler() != crate::dlss::DLSS => text("status.neural_needs_dlss").to_owned(),
        Now::Waiting => text("status.neural_next_frame").to_owned(),
        Now::Failed => format("status.not_there", &[&GIVEN_UP.get().map_or("", String::as_str)]),
    }
}

/// u0 the upscaled picture (read and written), u1 `shown`, u2 `reworked`;
/// b0 the picture's size and whether it is linear HDR (FFX_HDR).
const PASSES: &str = r#"
cbuffer Picture : register(b0) { uint2 size; uint hdr; };
RWTexture2D<float4> upscaled : register(u0);
RWTexture2D<float4> shown : register(u1);
RWTexture2D<float4> reworked : register(u2);
static const float GAMMA = 2.2;
// The linear level the tone map takes to one half.
static const float HALF = 1.0;
float3 to_linear(float3 c) { return pow(saturate(c), GAMMA); }

[numthreads(8, 8, 1)]
void encode(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float3 rgb = upscaled[id.xy].rgb;
    // No number, or infinite: black, which the network leaves alone.
    if (any(isnan(rgb)) || any(isinf(rgb))) rgb = 0.0;
    rgb = max(rgb, 0.0);
    if (!hdr) {
        shown[id.xy] = float4(saturate(rgb), 1.0);
        return;
    }
    float largest = max(max(rgb.r, rgb.g), rgb.b);
    shown[id.xy] = float4(pow(saturate(rgb / (HALF + largest)), 1.0 / GAMMA), 1.0);
}

[numthreads(8, 8, 1)]
void decode(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float4 c = upscaled[id.xy];
    if (!hdr) {
        float3 made = reworked[id.xy].rgb;
        if (!any(isnan(made)) && !any(isinf(made))) upscaled[id.xy] = float4(saturate(made), c.a);
        return;
    }
    float3 before = to_linear(shown[id.xy].rgb);
    float3 after = to_linear(reworked[id.xy].rgb);
    if (any(isnan(after)) || any(isinf(after))) return;
    // The change as a ratio; near black as a difference (a ratio there is noise).
    float3 ratio = clamp(after / max(before, 1e-3), 0.0, 8.0);
    float3 dark = step(before, 1e-3);
    float3 rgb = lerp(c.rgb * ratio, c.rgb + (after - before) * HALF, dark);
    upscaled[id.xy] = float4(max(rgb, 0.0), c.a);
}
"#;

/// Root constants of the passes: the size, then HDR.
const CONSTANTS: u32 = 3;
/// Dispatches whose three views are kept before their slots come round again.
const RING: u32 = 64;

struct Passes {
    root: ID3D12RootSignature,
    encode: ID3D12PipelineState,
    decode: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    next: AtomicU32,
}

impl Passes {
    fn new(device: &ID3D12Device) -> windows::core::Result<Passes> {
        use windows::core::s;
        let encode = crate::host::compile(PASSES, s!("encode"), s!("cs_5_1"))?;
        let decode = crate::host::compile(PASSES, s!("decode"), s!("cs_5_1"))?;
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 3,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: 0,
        };
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: &range },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            ..Default::default()
        };
        // SAFETY: descriptions that point at live data through the calls; the
        // blob's bytes are used before it is dropped.
        unsafe {
            let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
            D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
            let blob = blob.ok_or_else(windows::core::Error::empty)?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
            let pipeline = |code: &[u8]| -> windows::core::Result<ID3D12PipelineState> {
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                })
            };
            let (encode, decode) = (pipeline(&encode)?, pipeline(&decode)?);
            let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: RING * 3,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            Ok(Passes {
                root,
                encode,
                decode,
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                next: AtomicU32::new(0),
            })
        }
    }

    /// Records `pipeline` over the three pictures, their views made in the
    /// ring's next slots.
    fn dispatch(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        pipeline: &ID3D12PipelineState,
        pictures: [(&ID3D12Resource, DXGI_FORMAT); 3],
        size: [u32; 2],
        hdr: bool,
    ) {
        let constants = [size[0], size[1], u32::from(hdr)];
        let slot = self.next.fetch_add(1, Relaxed) % RING * 3;
        // SAFETY: an open list; slots of our heap; live resources; our heap,
        // root signature and pipelines, which live as long as the process.
        unsafe {
            for (at, (picture, format)) in pictures.into_iter().enumerate() {
                let cpu = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: self.cpu + (slot as usize + at) * self.step as usize };
                let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                device.CreateUnorderedAccessView(picture, None::<&ID3D12Resource>, Some(&view), cpu);
                crate::shows::wrote(cpu, Some(picture), "as a view of the passes around neural rendering");
            }
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(pipeline);
            list.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
            let table = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: self.gpu + u64::from(slot) * u64::from(self.step) };
            list.SetComputeRootDescriptorTable(1, table);
            list.Dispatch(size[0].div_ceil(8), size[1].div_ceil(8), 1);
        }
    }
}

/// The feature with its parameter map and the two pictures it reads and
/// writes. Every list that used them holds a share until it has run.
struct Feature {
    handle: usize,
    params: usize,
    release: crate::dlss::ReleaseFeature,
    destroy: crate::dlss::DestroyParams,
    shown: ID3D12Resource,
    reworked: ID3D12Resource,
    output: [u32; 2],
    /// The context dispatch that would follow its last evaluation.
    next_dispatch: std::sync::atomic::AtomicU64,
}

// SAFETY: the core's objects are used under `crate::dlss::lock`; D3D12
// objects are free-threaded.
unsafe impl Send for Feature {}
// SAFETY: as above.
unsafe impl Sync for Feature {}

impl Drop for Feature {
    fn drop(&mut self) {
        let _held = crate::dlss::lock();
        // SAFETY: a handle and a map from the core, used by nothing still to
        // run (every list that evaluated it held a share).
        unsafe {
            let result = (self.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(result = %result_text(result), "DLSS NR: the feature could not be released");
            }
            (self.destroy)(self.params as *mut Params);
        }
    }
}

/// Why, once given up.
static GIVEN_UP: OnceLock<String> = OnceLock::new();
static FEATURE: Mutex<Option<Arc<Feature>>> = Mutex::new(None);
/// [`FEATURE`] may hold one (read at each frame without its lock).
static HELD: AtomicBool = AtomicBool::new(false);

fn give_up(why: std::fmt::Arguments<'_>) {
    LIVE.store(0, Relaxed);
    if GIVEN_UP.set(why.to_string()).is_ok() {
        tracing::warn!("DLSS NR: off for this run, the picture stays as DLSS made it: {why}");
    }
}

/// The passes, made at the first call; none once given up.
fn start(host: &crate::host::Host) -> Option<&'static Passes> {
    static PASSES_MADE: OnceLock<Option<Passes>> = OnceLock::new();
    PASSES_MADE
        .get_or_init(|| {
            Passes::new(&host.device).map_err(|e| give_up(format_args!("its passes ({e})"))).ok()
        })
        .as_ref()
}

/// A picture of `size`, in the unordered access state.
fn picture(device: &ID3D12Device, size: [u32; 2]) -> windows::core::Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: PICTURE,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, WRITTEN, None, &mut made)? };
    let made = made.ok_or_else(windows::core::Error::empty)?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Ok(made)
}

/// The format shaders read and write a colour texture of `format` in.
fn typed(format: DXGI_FORMAT) -> DXGI_FORMAT {
    match format {
        DXGI_FORMAT_R32G32B32A32_TYPELESS => DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        f => f,
    }
}

/// A transition of one of our pictures.
fn transition(
    list: &ID3D12GraphicsCommandList,
    picture: &ID3D12Resource,
    [before, after]: [D3D12_RESOURCE_STATES; 2],
) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: a borrowed pointer the barrier never releases.
                pResource: unsafe { std::mem::transmute_copy(picture) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    // SAFETY: an open list and a live resource.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Every unordered access before is done before any after.
fn writes_done(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() };
    // SAFETY: an open list; no resource named: all of them.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// What the title's upscaler dispatch gave (`crate::dlss` `dispatch`).
pub(crate) struct Inputs {
    /// The host copies: the upscaled picture in the unordered access layout,
    /// depth and motion vectors as shaders read them.
    pub output: *mut c_void,
    pub depth: *mut c_void,
    pub vectors: *mut c_void,
    pub render: [u32; 2],
    pub vectors_scale: [f32; 2],
    /// The vectors are at the output's size, not the render's.
    pub vectors_at_output: bool,
    pub depth_inverted: bool,
    /// The output is linear HDR (FFX_HDR), not a 0 to 1 picture.
    pub hdr: bool,
    pub reset: bool,
    /// The context dispatch's number: one that does not follow the last
    /// evaluation restarts the history.
    pub dispatch: u64,
}

/// Makes the feature for an output of `output`, on `list`.
fn make(ngx: &Ngx, device: &ID3D12Device, list: &HostList, output: [u32; 2]) -> Option<Feature> {
    let pictures = picture(device, output).and_then(|shown| Ok((shown, picture(device, output)?)));
    let (shown, reworked) = pictures.map_err(|e| give_up(format_args!("its pictures ({e})"))).ok()?;
    let _held = crate::dlss::lock();
    let mut params = std::ptr::null_mut();
    // SAFETY: the core's export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        give_up(format_args!("no parameters ({})", result_text(result)));
        return None;
    }
    let map = Map { params, layout: ngx.layout };
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"DLSSNR.Width", output[0]);
    map.set_u32(c"DLSSNR.Height", output[1]);
    map.set_u32(c"DLSSNR.Hint.Render.Preset", 0);
    map.set_f32(c"DLSSNR.ScalingRatio", 1.0);
    // Its card memory goes with it, at a new size or turned off in the menu.
    map.set_i32(c"FreeMemOnReleaseFeature", 1);
    // Max quality. The DLL takes 2, 4 and 5 only: another fails the making.
    map.set_i32(c"PerfQualityValue", 2);
    let mut handle = std::ptr::null_mut();
    let own_used = || crate::host::host().and_then(|h| h.video_memory_groups()).map(|[own, _]| own[1]);
    let before = own_used();
    // SAFETY: an open host list, a map of the core's and its out pointer.
    let result = unsafe { (ngx.create)(list.list.as_raw(), NGX_FEATURE_NEURAL_RENDERING, params, &mut handle) };
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        give_up(format_args!(
            "NGX made no feature ({}); it needs nvngx_dlssnr.dll as NVIDIA signed it, in LEONIDA_DLSS_NR_DIR or beside \
             nvngx_dlss.dll",
            result_text(result)
        ));
        return None;
    }
    tracing::info!(
        output = format_args!("{}x{}", output[0], output[1]),
        look = ?look(),
        pictures_mb = (u64::from(output[0]) * u64::from(output[1]) * 8 * 2) >> 20,
        card_mb = before.zip(own_used()).map(|(b, a)| (a as i64 - b as i64) >> 20),
        "DLSS NR: feature made (pictures_mb: our two pictures, counted with sharpening; card_mb: what the card's own \
         memory in use grew by around the feature's making, by the system's count)"
    );
    Some(Feature {
        handle: handle as usize,
        params: params as usize,
        release: ngx.release,
        destroy: ngx.destroy,
        shown,
        reworked,
        output,
        next_dispatch: 0.into(),
    })
}

/// Turned off, or given up: the feature goes, with its card memory, once the
/// lists that evaluated it have run (each holds a share).
fn let_go() {
    if !HELD.swap(false, Relaxed) {
        return;
    }
    LIVE.store(0, Relaxed);
    let old = FEATURE.lock().unwrap_or_else(|e| e.into_inner()).take();
    // Outside the lock: the last share releases the feature.
    drop(old);
}

/// DLSS's evaluation was recorded into `list`: neural rendering behind it,
/// over the same output, where it is asked for.
pub(crate) fn record(ngx: &Ngx, list: &HostList, state: &mut crate::draw::State, inputs: &Inputs) {
    if !asked() || GIVEN_UP.get().is_some() || lacks().is_some() {
        let_go();
        return;
    }
    // Diagnostics: on and off in turn (`LEONIDA_AB=<s>,LEONIDA_DLSS_NR`).
    #[cfg(feature = "diagnostics")]
    if crate::ab::pick("LEONIDA_DLSS_NR") == Some(false) {
        return;
    }
    let Some(host) = crate::host::host() else { return };
    let Some(passes) = start(host) else { return };
    // SAFETY: the host copy of the title's output, alive through this call.
    let Some(output) = (unsafe { ID3D12Resource::from_raw_borrowed(&inputs.output) }) else { return };
    // SAFETY: a live resource.
    let desc = unsafe { output.GetDesc() };
    let size = [desc.Width as u32, desc.Height];
    crate::cardzones::own(list, "layer: DLSS neural rendering");
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "DLSS neural rendering (ours), over DLSS's output".to_owned());
    let (feature, old) = {
        let mut slot = FEATURE.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(f) if f.output == size && !REMAKE.load(Relaxed) => (Some(f.clone()), None),
            _ => {
                let made = make(ngx, &host.device, list, size).map(Arc::new);
                REMAKE.store(false, Relaxed);
                HELD.store(made.is_some(), Relaxed);
                (made.clone(), std::mem::replace(&mut *slot, made))
            }
        }
    };
    // Goes outside the locks: the last share releases the feature.
    drop(old);
    let Some(feature) = feature else {
        // A failed making may have set heaps or a root signature of NGX's.
        state.after_foreign(list);
        return;
    };
    let l = &list.list;
    let pictures = [(output, typed(desc.Format)), (&feature.shown, PICTURE), (&feature.reworked, PICTURE)];
    writes_done(l);
    passes.dispatch(&host.device, l, &passes.encode, pictures, size, inputs.hdr);
    transition(l, &feature.shown, [WRITTEN, READ]);
    let result = {
        let _held = crate::dlss::lock();
        let map = Map { params: feature.params as *mut Params, layout: ngx.layout };
        set_inputs(&map, &feature, inputs);
        // SAFETY: an open host list, a live feature and its map.
        let result =
            unsafe { (ngx.evaluate)(l.as_raw(), feature.handle as *const c_void, map.params, std::ptr::null()) };
        let next = if succeeded(result) { inputs.dispatch.wrapping_add(1) } else { 0 };
        feature.next_dispatch.store(next, Relaxed);
        result
    };
    transition(l, &feature.shown, [READ, WRITTEN]);
    writes_done(l);
    if succeeded(result) {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::info!("DLSS NR: first evaluation recorded"));
        LIVE.store(1, Relaxed);
        passes.dispatch(&host.device, l, &passes.decode, pictures, size, inputs.hdr);
        writes_done(l);
    } else {
        give_up(format_args!("an evaluation failed ({})", result_text(result)));
    }
    state.after_foreign(list);
    // The list's run needs the feature and its pictures.
    list.hold(Box::new(feature));
}

fn set_inputs(map: &Map, feature: &Feature, inputs: &Inputs) {
    let vectors = if inputs.vectors_at_output { feature.output } else { inputs.render };
    for (name, resource, size) in [
        ("DLSSNR.Color", feature.shown.as_raw(), feature.output),
        ("DLSSNR.Output", feature.reworked.as_raw(), feature.output),
        ("DLSSNR.Depth", inputs.depth, inputs.render),
        ("DLSSNR.MVec", inputs.vectors, vectors),
    ] {
        let named = |field: &str| CString::new(format!("{name}{field}")).unwrap_or_default();
        map.set_resource(&named(""), resource);
        map.set_u32(&named("SubrectBaseX"), 0);
        map.set_u32(&named("SubrectBaseY"), 0);
        map.set_u32(&named("SubrectWidth"), size[0]);
        map.set_u32(&named("SubrectHeight"), size[1]);
    }
    let scale = |v: f32| if v == 0.0 { 1.0 } else { v };
    map.set_f32(c"DLSSNR.MVecScaleX", scale(inputs.vectors_scale[0]));
    map.set_f32(c"DLSSNR.MVecScaleY", scale(inputs.vectors_scale[1]));
    map.set_i32(c"DLSSNR.DepthInverted", i32::from(inputs.depth_inverted));
    let reset = inputs.reset || feature.next_dispatch.load(Relaxed) != inputs.dispatch;
    map.set_i32(c"DLSSNR.Reset", i32::from(reset));
    map.set_i32(c"DLSSNR.Enabled", 1);
    map.set_i32(c"DLSSNR.UseAutoMask", 0);
    map.set_u32(c"DLSSNR.MaskBlendMode", 0);
    map.set_i32(c"DLSSNR.UICorrection", 0);
    let look = look();
    if let Some(style) = look.style {
        map.set_u32(c"DLSSNR.Style", style);
    }
    let strengths: [(&CStr, f32); 5] = [
        (c"DLSSNR.Intensity", look.strengths[INTENSITY]),
        (c"DLSSNR.GlobalToneStrength", look.strengths[TONE]),
        (c"DLSSNR.LocalToneStrength", look.strengths[TONE]),
        (c"DLSSNR.LocalStructureStrength", look.strengths[STRUCTURE]),
        (c"DLSSNR.SkinStructureStrength", look.strengths[SKIN]),
    ];
    for (name, strength) in strengths {
        map.set_f32(name, strength);
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn any_card_is_asked_for_by_one_on_or_true_only() {
        assert!(super::any_card_of(Some("1")));
        assert!(super::any_card_of(Some(" on ")));
        assert!(super::any_card_of(Some("true")));
        assert!(!super::any_card_of(None));
        assert!(!super::any_card_of(Some("0")));
        assert!(!super::any_card_of(Some("yes please")));
    }

    use super::{INTENSITY, Lacks, Look, Now, PASSES, SKIN, TONE, lacks_of, now_of};

    #[test]
    fn strengths_are_given_where_nothing_is_set_and_kept_in_range() {
        let unset = Look::read(|_| None);
        assert_eq!(unset, Look { strengths: [1.0, 0.5, 0.5, 0.5], style: None });
        let set = Look::read(|name| {
            Some(
                match name {
                    "LEONIDA_DLSS_NR_INTENSITY" => " 0.25 ",
                    "LEONIDA_DLSS_NR_TONE" => "7",
                    "LEONIDA_DLSS_NR_STRUCTURE" => "NaN",
                    "LEONIDA_DLSS_NR_SKIN" => "-1",
                    _ => "2",
                }
                .to_owned(),
            )
        });
        assert_eq!(set, Look { strengths: [0.25, 1.0, 0.5, 0.0], style: Some(2) });
        assert_eq!(Look::read(|_| Some("3".to_owned())).style, None);
    }

    #[test]
    fn a_strength_of_the_menu_is_kept_in_range_and_default_goes_back() {
        let mut look = Look::read(|_| Some("0.25".to_owned()));
        look.set(TONE, Some(3.0));
        look.set(SKIN, Some(f32::NAN));
        look.set(INTENSITY, None);
        assert_eq!(look.strengths, [1.0, 1.0, 0.25, 0.5]);
    }

    #[test]
    fn it_runs_only_once_a_frame_went_through_the_network() {
        assert_eq!(now_of(false, true, true), Now::Off);
        assert_eq!(now_of(true, true, true), Now::Failed);
        assert_eq!(now_of(true, false, false), Now::Waiting);
        assert_eq!(now_of(true, false, true), Now::Running);
    }

    #[test]
    fn it_needs_the_card_and_then_the_dll_in_one_of_the_folders() {
        let empty = std::env::temp_dir().join(format!("leonida-nr-empty-{}", std::process::id()));
        let there = std::env::temp_dir().join(format!("leonida-nr-there-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        std::fs::write(there.join(super::DLL), b"x").unwrap();
        let both = [empty.clone(), there.clone()];
        assert_eq!(lacks_of(false, both.clone().into_iter()), Some(Lacks::Card));
        assert_eq!(lacks_of(true, [empty.clone()].into_iter()), Some(Lacks::Dll));
        assert_eq!(lacks_of(true, both.into_iter()), None);
        let _ = std::fs::remove_dir_all(empty);
        let _ = std::fs::remove_dir_all(there);
    }

    /// With the system's compiler, as at the first dispatch.
    #[test]
    fn the_passes_around_the_network_compile() {
        use windows::core::s;
        for entry in [s!("encode"), s!("decode")] {
            assert!(crate::host::compile(PASSES, entry, s!("cs_5_1")).is_ok());
        }
    }
}
