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
//! card: the count a minute goes to the log at INFO.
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

pub(crate) mod temporal;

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

/// The pass, mirroring [`clamp`]. Constants: the texture's size, the
/// render size, k and the floor. `t0` the title's colour, `u0` ours, `u1`
/// the count of pixels changed.
pub(crate) const SHADER: &str = r"
cbuffer Constants : register(b0) {
    uint2 size;
    uint2 render;
    float k;
    float floor_luma;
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
    float4 o = c;
    bool change = false;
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
    clamped[id.xy] = o;
    if (change) {
        changed.InterlockedAdd(0, 1u);
    }
}
";

/// The constants' 32-bit values.
const CONSTANTS: u32 = 6;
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
static REPORTED: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
const REPORT_EVERY: Duration = Duration::from_secs(60);

fn give_up(why: String) {
    if GIVEN_UP.set(why.clone()).is_ok() {
        tracing::warn!("upscaler firefly clamp: given up for the run; the upscaler gets the title's colour: {why}");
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
    /// The count on the card (4 bytes, unordered access) and its read-back
    /// copy, mapped for the run.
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

pub(crate) fn buffer(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> windows::core::Result<ID3D12Resource> {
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
            read_back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 4 }), Some(&mut mapped))?;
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

    /// The count the card last copied back (a frame or two late).
    fn seen(&self) -> u32 {
        // SAFETY: the mapping of 4 aligned bytes kept for the run; the card
        // writes it whole.
        unsafe { self.seen.read_volatile() }
    }
}

/// Whether shaders on the host can read `format` and store to it through
/// a typed unordered access view.
pub(crate) fn usable(device: &ID3D12Device, format: DXGI_FORMAT) -> bool {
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
    let settings = settings()?;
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
        settings.k.to_bits(),
        settings.floor.to_bits(),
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
    list.note_op(|| "upscaler firefly clamp (ours): the colour's outliers clamped into our texture".to_owned());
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
        l.CopyBufferRegion(&pass.read_back, 0, &pass.count, 0, 4);
        l.ResourceBarrier(&[transition(&pass.count, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
    }
    list.keep(&texture);
    state.after_foreign(list);
    PASSES.fetch_add(1, Relaxed);
    report(pass.seen());
    Some(texture)
}

/// The count a minute, at INFO, once a minute at most (the first report
/// a minute after the first pass).
fn report(seen: u32) {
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
    let clamped = seen.wrapping_sub(before);
    tracing::info!(
        clamped,
        passes,
        per_pass = format_args!("{:.2}", f64::from(clamped) / passes.max(1) as f64),
        seconds = elapsed.as_secs(),
        "upscaler firefly clamp: pixels clamped since the last report (LEONIDA_UPSCALER_FIREFLY_CLAMP)"
    );
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_FLOOR, DEFAULT_K, Outcome, SHADER, Settings, clamp, luma, parse};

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

    #[cfg(windows)]
    #[test]
    fn the_shader_compiles() {
        crate::host::compile(SHADER, windows::core::s!("main"), windows::core::s!("cs_5_1")).expect("the firefly shader");
    }
}
