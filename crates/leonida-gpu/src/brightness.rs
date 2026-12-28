//! How bright DLSS Super Resolution is to take the title's colour: a texture of one texel, written each frame by a program of ours.
//!
//! The title asks its upscaler to find the exposure, and DLSS did (`LEONIDA_DLSS_AUTO_EXPOSURE=1`). At night it then takes the colour as so much
//! brighter that preset K keeps a surface's black samples instead of averaging them with its lit ones: dark specks on roads under headlights,
//! 5.9 to 6.2 % of a night view's pixels where a constant 8 leaves 3.9 to 4.1 % (RTX 4070 Laptop, 1440p Quality). At 1 people who run at night
//! leave copies of themselves behind. By day 8 is too much (stairs along cables, dark specks around cars), and 1 is right.
//!
//! So the program looks at the light of the colour at 64 x 32 places, and gives a number from 1 (a day) to 8 (a dark night) by the mean of the
//! logarithms, which a few lamps do not move. It follows the light within a second, and at once after a reset. The program is the native
//! engine's file (`exposure.hlsl`), and so are the two lights (its `exposure.rs`): what is found for one holds for both.
//!
//! Where it cannot be made, DLSS finds the exposure as before. Ray Reconstruction always does.
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::HostList;

const SHADER: &str = include_str!("../../../native/crates/leonida-native-pc/shaders/exposure.hlsl");
/// The logarithms (base 2) of the light at which it is day, and night.
const LIGHTS: [f32; 2] = [-3.0, -7.0];
/// The largest number, a logarithm: 8.
const MOST: f32 = 3.0;
/// How long it takes to follow the light for the most part, in seconds.
const FOLLOWS: f32 = 0.35;
/// Longer ago than this, what was there before says nothing any more.
const GAP: Duration = Duration::from_millis(250);
/// Tables of two views in our heap, used in turn: more than frames are in flight.
const TABLES: u32 = 64;
const CONSTANTS: u32 = 7;
/// The state the texel rests in: read by shaders.
const REST: D3D12_RESOURCE_STATES =
    D3D12_RESOURCE_STATES(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0 | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE.0);
const SAYS: Duration = Duration::from_secs(60);

/// Who says how bright DLSS Super Resolution takes the colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    /// This program.
    Ours,
    /// DLSS finds it, as the title asks of its own upscaler.
    Dlss,
    /// Always 8.
    Night,
}

fn who_of(said: Option<&str>) -> Who {
    match said.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Who::Dlss,
        "0" | "off" | "false" | "no" => Who::Night,
        _ => Who::Ours,
    }
}

/// `LEONIDA_DLSS_AUTO_EXPOSURE`, read once; DLSS where ours could not be made.
pub(crate) fn who() -> Who {
    static SAID: OnceLock<Who> = OnceLock::new();
    let who = *SAID.get_or_init(|| {
        let who = who_of(std::env::var("LEONIDA_DLSS_AUTO_EXPOSURE").ok().as_deref());
        tracing::info!(?who, "DLSS: who says how bright Super Resolution takes the colour (LEONIDA_DLSS_AUTO_EXPOSURE)");
        who
    });
    if who == Who::Ours && matches!(PASS.get(), Some(None)) { Who::Dlss } else { who }
}

/// The presets of Super Resolution that read the number they are given: J and K, says NVIDIA's guide (3.9). L finds it by itself whatever it is given, and of M
/// nothing is said there.
const TAKEN_BY: [u32; 2] = [10, 11];

/// [`who`], for a feature of `preset`: DLSS where it would not read ours.
pub(crate) fn who_for(preset: u32) -> Who {
    match who() {
        Who::Ours if !TAKEN_BY.contains(&preset) => Who::Dlss,
        who => who,
    }
}

/// How much of the new number is taken after so many seconds.
fn weight(seconds: f32) -> f32 {
    1.0 - (-seconds / FOLLOWS).exp()
}

#[derive(Default)]
struct Kept {
    frames: u32,
    last: Option<Instant>,
    said: Option<Instant>,
}

struct Pass {
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    texel: ID3D12Resource,
    words: ID3D12Resource,
    back: ID3D12Resource,
    seen: *const f32,
    kept: Mutex<Kept>,
}

// SAFETY: D3D12 objects are free-threaded; `seen` points into a mapping kept for the process, read only.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

static PASS: OnceLock<Option<Pass>> = OnceLock::new();

impl Pass {
    fn new(device: &ID3D12Device) -> windows::core::Result<Pass> {
        use windows::core::s;
        let range = |kind, at| D3D12_DESCRIPTOR_RANGE {
            RangeType: kind,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: at,
        };
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1)];
        let params = [
            crate::host::root_param_constants(0, CONSTANTS),
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: ranges.len() as u32, pDescriptorRanges: ranges.as_ptr() },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            // u0, space1: what it says, a root view.
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
                Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 1 } },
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
        let words = crate::firefly::buffer(device, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON)?;
        let back = crate::firefly::buffer(device, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST)?;
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let texel_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 1,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R32_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        // SAFETY: the description points at the live parameters and ranges; the blob's bytes are used before it is dropped; plain creations; the
        // read-back mapping, kept for the run.
        unsafe {
            let mut texel: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &texel_desc, REST, None, &mut texel)?;
            let texel = texel.ok_or_else(windows::core::Error::empty)?;
            crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &texel);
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
            let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            let views: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: TABLES * 2,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })?;
            let mut mapped: *mut c_void = std::ptr::null_mut();
            back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 8 }), Some(&mut mapped))?;
            if mapped.is_null() {
                return Err(windows::core::Error::empty());
            }
            Ok(Pass {
                cpu: views.GetCPUDescriptorHandleForHeapStart().ptr,
                gpu: views.GetGPUDescriptorHandleForHeapStart().ptr,
                step: device.GetDescriptorHandleIncrementSize(kind),
                views,
                root,
                pipeline,
                texel,
                words,
                back,
                seen: mapped.cast::<f32>().cast_const(),
                kept: Mutex::default(),
            })
        }
    }
}

/// Records it into `list`: `colour`, readable by shaders, is drawn in its first `render` texels, and the title multiplied it by `pre_exposure`. The texture
/// for DLSS, readable; none where it cannot be made.
pub(crate) fn record(
    list: &HostList,
    state: &mut crate::draw::State,
    colour: &ID3D12Resource,
    render: [u32; 2],
    pre_exposure: f32,
    reset: bool,
) -> Option<ID3D12Resource> {
    let device = &crate::host::host()?.device;
    let made = || {
        Pass::new(device).inspect_err(|e| tracing::warn!("DLSS: it finds how bright the colour is by itself, ours could not be made ({e})")).ok()
    };
    let pass = PASS.get_or_init(made).as_ref()?;
    // SAFETY: a live resource.
    let desc = unsafe { colour.GetDesc() };
    let now = Instant::now();
    let mut kept = pass.kept.lock().unwrap_or_else(|e| e.into_inner());
    let since = kept.last.replace(now).map(|last| now.saturating_duration_since(last)).filter(|since| !reset && *since <= GAP);
    kept.frames = kept.frames.wrapping_add(1);
    let slot = kept.frames % TABLES * 2;
    if kept.frames > 8 && kept.said.is_none_or(|said| now.saturating_duration_since(said) >= SAYS) {
        kept.said = Some(now);
        // SAFETY: the mapping of 8 aligned bytes kept for the run; a frame or two old.
        let [light, number] = unsafe { [pass.seen.read_volatile(), pass.seen.add(1).read_volatile()] };
        tracing::info!(
            "DLSS: the colour is taken as {number:.2} times as bright: its light is 2^{light:.2}, the title multiplied it by {pre_exposure} ({} and more: a day, 1; {} and less: a night, 8)",
            LIGHTS[0],
            LIGHTS[1]
        );
    }
    drop(kept);
    let [day, night] = LIGHTS;
    let constants: [u32; CONSTANTS as usize] = [
        render[0].min(desc.Width as u32),
        render[1].min(desc.Height),
        pre_exposure.to_bits(),
        day.to_bits(),
        night.to_bits(),
        MOST.to_bits(),
        since.map_or(1.0, |since| weight(since.as_secs_f32())).to_bits(),
    ];
    let cpu = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: pass.cpu + ((slot + at) * pass.step) as usize };
    let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: crate::mvfg::read_format(desc.Format),
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D12_TEX2D_SRV { MipLevels: 1, ..Default::default() } },
    };
    let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC { Format: DXGI_FORMAT_R32_FLOAT, ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D, ..Default::default() };
    use crate::host::transition;
    #[cfg(feature = "diagnostics")]
    list.note_op(|| "how bright DLSS takes the colour (ours)".to_owned());
    let l = &list.list;
    // SAFETY: an open list; a table of our heap that no list in flight uses; the title's colour, live through the dispatch and readable; our objects, which
    // live as long as the process; constants of the root signature's count.
    unsafe {
        device.CreateShaderResourceView(colour, Some(&srv), cpu(0));
        crate::shows::wrote(cpu(0), Some(colour), "as the view of the upscaler's colour its light is seen through");
        device.CreateUnorderedAccessView(&pass.texel, None::<&ID3D12Resource>, Some(&uav), cpu(1));
        crate::shows::wrote(cpu(1), Some(&pass.texel), "as the view of how bright DLSS takes the colour");
        l.settle();
        l.ResourceBarrier(&[transition(&pass.texel, REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
        l.SetDescriptorHeaps(&[Some(pass.views.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pipeline);
        l.SetComputeRoot32BitConstants(0, CONSTANTS, constants.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: pass.gpu + u64::from(slot * pass.step) });
        l.SetComputeRootUnorderedAccessView(2, pass.words.GetGPUVirtualAddress());
        l.Dispatch(1, 1, 1);
        l.ResourceBarrier(&[
            transition(&pass.texel, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, REST),
            transition(&pass.words, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE),
        ]);
        l.CopyBufferRegion(&pass.back, 0, &pass.words, 0, 8);
        l.ResourceBarrier(&[transition(&pass.words, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
    }
    state.after_foreign(list);
    Some(pass.texel.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ours_unless_somebody_says_otherwise() {
        assert_eq!([None, Some(""), Some("1"), Some(" Off "), Some("x")].map(who_of), [Who::Ours, Who::Ours, Who::Dlss, Who::Night, Who::Ours]);
    }

    #[test]
    fn what_is_said_goes_by_the_preset() {
        // (Nothing said: ours, which J and K alone read.)
        if who() == Who::Ours {
            assert_eq!([10, 11, 12, 13, 0].map(who_for), [Who::Ours, Who::Ours, Who::Dlss, Who::Dlss, Who::Dlss]);
        }
    }

    /// The compiler Windows has takes the native engine's file, which that engine gives another one.
    #[test]
    fn the_program_compiles_here_too() {
        let code = crate::host::compile(SHADER, windows::core::s!("main"), windows::core::s!("cs_5_1"));
        assert!(code.as_ref().is_ok_and(|c| !c.is_empty()), "{:?}", code.err());
    }

    /// The two lights and the rest are the native engine's numbers.
    #[test]
    fn the_numbers_are_the_native_engine_s() {
        let theirs = include_str!("../../../native/crates/leonida-native-pc/src/render/exposure.rs").replace("\r\n", "\n");
        for line in [
            format!("const LIGHTS: [f32; 2] = [{:?}, {:?}];", LIGHTS[0], LIGHTS[1]),
            format!("const MOST: f32 = {MOST:?};"),
            format!("const FOLLOWS: f32 = {FOLLOWS:?};"),
        ] {
            assert!(theirs.contains(&line), "{line}");
        }
        assert!(weight(0.0) == 0.0 && weight(1.0 / 30.0) < 0.12 && weight(1.0) > 0.9);
    }
}
