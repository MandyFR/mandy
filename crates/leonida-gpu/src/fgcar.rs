//! The car the player drives, in the frames FSR 3.1 generates.
//!
//! In a chase camera the car stays where it is on the screen and the road runs under it. FSR 3.1's frame
//! interpolation then drags the car's lower rows and its shadow along with the road, for three reasons of its own:
//!
//! - it takes a surface's depth in the generated frame, and in the one before, to be its depth in the current frame.
//!   The road behind the car comes nearer by half a metre and more in half a frame, and so counts as nearer than the
//!   bumper it is shown under: its motion wins the bumper's place, and the car's colour is not refused where the road
//!   it hid comes out from under it;
//! - the car's shadow is painted on the road, whose motion vectors say that it moves away with it. It does not: the
//!   two samples the generator mixes are on either side of its edge, which is drawn twice, a road's step apart;
//! - where the car hid the road in one frame, the other's sample is shown alone, and brings the light of its own place
//!   (the glow of the rear lamps) with it.
//!
//! All of it follows from the depth and the motion vectors the generator is given, which are the title's, so nothing
//! of AMD's is changed: it is given corrected copies ([`Fix::record`], `fgcar.hlsl`). The car is said to be nearer than
//! the road that comes from under it; its shade, where the road's own motion would take it from two places that
//! differ, is said to stay on the screen, and to be nearer than the road too. The generator's own rules do the rest: a
//! sample behind something nearer is refused, and the other real frame's taken alone. Every other pixel is handed over
//! bit for bit, and so is every pixel where no car is held by a chase camera or the road does not move.
//!
//! For FSR 3.1's interpolation ([`wanted`]), unless `LEONIDA_FG_CAR_FIX=0`: not for FSR 4's model, DittoSR, XeSS or the
//! layer's own generator, which are given what they were.
//!
//! And for DLSS's, with `LEONIDA_FG_CAR_FIX_DLSS=1` only ([`ForDlss`]), on both its ways: Streamline's (`crate::slfg`)
//! and leonida's own (`crate::dlssfg`). It takes the same depth and motion vectors by the same rules (NVIDIA's DLSS-FG
//! guide: from the current frame to the one before, y down, in pixels of their own texture once scaled), and mixes them
//! with an optical flow of its own, which keeps the car itself whole: only the edges of what stays with it are held
//! ([`DLSS`]).
//!
//! What marks the car in the title's stencil, where its chase camera holds it and what its shadow needs are adapted
//! from a GPL-3.0-or-later port (docs/credits.md), which puts programs of its own in the place of two of AMD's.

use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::transition;

const SOURCE: &str = include_str!("fgcar.hlsl");

/// The variable that turns it off.
const SWITCH: &str = "LEONIDA_FG_CAR_FIX";
/// The one that turns it on for DLSS's frame generation.
const SWITCH_DLSS: &str = "LEONIDA_FG_CAR_FIX_DLSS";

/// What the card's time of the passes goes under (`crate::cardzones`).
pub(crate) const CARD: &str = "layer: FSR frame generation's car";
pub(crate) const CARD_DLSS: &str = "layer: DLSS frame generation's car";

/// What differs by the generator the inputs are for.
#[derive(Debug)]
struct For {
    name: &'static str,
    switch: &'static str,
    /// `RoadLeastPx` in the shader: so many render pixels, and this share of the render height.
    road_least: [f32; 2],
    /// `Whole` in the shader.
    whole: bool,
    /// It is given copies no shader writes ([`Pair`]).
    copied: bool,
}

const FSR: For = For {
    name: "FSR frame generation",
    switch: SWITCH,
    road_least: [6.0, 0.0],
    whole: true,
    copied: true,
};
/// DLSS keeps the car's lower rows by itself, on its optical flow, and draws a shard of the shadow's side edge a road's
/// step down the road (seen with its own DLL 310.9 over the road of the tests). So the edges alone are held for it: with
/// the whole shade held as FSR needs, the road's grain in it stands still, and an edge that bounces with the car is
/// drawn twice. And only from where the road goes a twentieth of the picture's height a frame: slower, its own frame is
/// the better one.
const DLSS: For = For {
    name: "DLSS frame generation",
    switch: SWITCH_DLSS,
    road_least: [0.0, 0.05],
    whole: false,
    copied: false,
};

// The shader's PASS numbers.
const START: usize = 0;
const FIND: usize = 1;
const GATHER: usize = 2;
const SETTLE: usize = 3;
const CAR: usize = 4;
const STAY: usize = 5;
const GIVE: usize = 6;
const PASSES: usize = 7;

/// A table's views: t0-t4 (stencil, motion, depth, picture, brightness before), u0-u4 (depth and motion given,
/// brightness, marks, the car's figures).
const TABLE: u32 = 10;
const SRVS: u32 = 5;
/// The tables of a fix's heap. A frame takes a free one, which is free again once the list that names it has run
/// ([`Table`]); the lists under way are a few.
const TABLES: u32 = 16;

/// The figures the shader keeps of the car (`FIGURES`).
const FIGURES: u32 = 12;

/// The state our textures rest in, as the title's copies: a shader's read outside the pixel stage.
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
const WRITTEN: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;

/// `Settings` in the shader.
#[repr(C)]
#[derive(Clone, Copy)]
struct Settings {
    size: [u32; 2],
    motion_scale: [f32; 2],
    depth_inverted: u32,
    before_valid: u32,
    picture_linear: u32,
    zoom: f32,
    picture_at: [f32; 2],
    picture_part: [f32; 2],
    road_least_px: f32,
    whole: u32,
}
const SETTINGS: u32 = (size_of::<Settings>() / 4) as u32;
const _: () = assert!(size_of::<Settings>() == 56);

/// `LEONIDA_FG_CAR_FIX`: on unless `0` or an off word; read once.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default(SWITCH))
}

/// Whether a context of `library`'s that runs the version `provider` is given corrected inputs with the switch `on`:
/// AMD's frame interpolation alone (3.x). FSR 4's generator is a model of its own rules, DittoSR's a warp.
fn wanted(library: crate::ffx::Library, provider: &str, on: bool) -> bool {
    on && library == crate::ffx::Library::Amd && provider.trim_start().starts_with("3.")
}

/// The fix for a context just made, if it is one that needs it ([`wanted`]) and it can be made.
pub(crate) fn for_context(
    device: &ID3D12Device,
    library: crate::ffx::Library,
    provider: &str,
    render: [u32; 2],
) -> Option<Fix> {
    if !wanted(library, provider, on()) {
        return None;
    }
    made(device, render, &FSR)
}

/// The fix for inputs of `render` for the generator `to`, if it can be made; said either way.
fn made(device: &ID3D12Device, render: [u32; 2], to: &'static For) -> Option<Fix> {
    let (name, switch) = (to.name, to.switch);
    match Fix::new(device, render, to) {
        Ok(fix) => {
            tracing::info!(
                "{name}: the player's car and its shadow are kept from being dragged along with the road ({switch}=0: as before)"
            );
            Some(fix)
        }
        Err(why) => {
            tracing::warn!("{name}: the player's car is left as it is: {why}");
            None
        }
    }
}

/// `LEONIDA_FG_CAR_FIX_DLSS=1` (off unless asked: nobody has compared it in play yet); read once.
fn dlss_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on(SWITCH_DLSS))
}

/// Whether DLSS's frame generation is given corrected inputs: a test's answer, else the environment's.
pub(crate) fn for_dlss() -> bool {
    crate::dlssfg::car_asked(dlss_on)
}

/// The fix of one of DLSS's two ways, made with the first frame it is asked for and again for inputs of another size.
/// Whoever records keeps the [`Lent`] until the list has run, and with it the fix: letting go of this one is safe at
/// any time.
#[derive(Default)]
pub(crate) struct ForDlss(Option<([u32; 2], Option<Arc<Fix>>)>);

/// What a list of DLSS's names of a fix, until it has run.
pub(crate) struct Lent {
    _table: Table,
    _fix: Arc<Fix>,
}

impl ForDlss {
    /// Records on `list` the depth and motion vectors DLSS is to be given for `f`. None: `f`'s own are to be given, and
    /// nothing was recorded.
    pub(crate) fn record(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        f: &Inputs,
    ) -> Option<([ID3D12Resource; 2], Lent)> {
        if self
            .0
            .as_ref()
            .is_none_or(|(render, _)| *render != f.render)
        {
            // (One that cannot be made is not asked for again at every frame.)
            self.0 = Some((f.render, made(device, f.render, &DLSS).map(Arc::new)));
        }
        let fix = self.0.as_ref()?.1.as_ref()?;
        let given = fix.record(list, f)?;
        let lent = Lent {
            _table: given.table,
            _fix: fix.clone(),
        };
        Some(([given.depth, given.vectors], lent))
    }

    /// A frame is given to DLSS as it is: the next one finds no brightness of the frame before.
    pub(crate) fn miss(&mut self) {
        if let Some((_, Some(fix))) = &self.0 {
            fix.miss();
        }
    }

    /// No longer asked for: its textures go, once the lists that name them have run.
    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }
}

/// The tables of a heap that no list under way names, by their first view. (No device in it: tested by itself.)
struct Tables(Mutex<Vec<u32>>);

impl Tables {
    fn new(count: u32, size: u32) -> Arc<Tables> {
        Arc::new(Tables(Mutex::new(
            (0..count).rev().map(|table| table * size).collect(),
        )))
    }

    /// A free one; None while lists under way name them all.
    fn take(self: &Arc<Self>) -> Option<Table> {
        let first = self.0.lock().unwrap_or_else(|e| e.into_inner()).pop()?;
        Some(Table {
            first,
            home: self.clone(),
        })
    }
}

/// A table of the heap, free again when this is dropped. Whoever records keeps it until the list it was recorded into
/// has run, as everything that list names (`crate::dlssfg` `Presenting::retire`: until its fence has passed).
pub(crate) struct Table {
    first: u32,
    home: Arc<Tables>,
}

impl Drop for Table {
    fn drop(&mut self) {
        self.home
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(self.first);
    }
}

/// The formats the depth and the stencil of a depth texture are read in; None without a stencil.
fn planes(format: DXGI_FORMAT) -> Option<[DXGI_FORMAT; 2]> {
    match format {
        DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => Some([
            DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS,
            DXGI_FORMAT_X32_TYPELESS_G8X24_UINT,
        ]),
        DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => Some([
            DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
            DXGI_FORMAT_X24_TYPELESS_G8_UINT,
        ]),
        _ => None,
    }
}

/// The format motion vectors of `format` are read in and handed over in; None for one not known to hold them whole.
fn motion_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match crate::mvfg::read_format(format) {
        two @ (DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R32G32_FLOAT) => Some(two),
        _ => None,
    }
}

/// How much larger the picture shows what stays before the camera when the vertical field of view goes from `before`
/// to `now` (radians), at most a tenth either way; 1 where either is not one.
fn zoom(before: Option<f32>, now: f32) -> f32 {
    let sane = |fov: f32| fov > 0.01 && fov < 3.1;
    match before {
        Some(before) if sane(before) && sane(now) => {
            ((before / 2.0).tan() / (now / 2.0).tan()).clamp(0.9, 1.1)
        }
        _ => 1.0,
    }
}

/// Why a frame's inputs are handed over as they are.
fn unfit(
    made_for: [u32; 2],
    render: [u32; 2],
    vectors_size: [u32; 2],
    depth: [u32; 2],
    vectors: [u32; 2],
) -> Option<String> {
    let text = |s: [u32; 2]| format!("{}x{}", s[0], s[1]);
    if render != made_for {
        return Some(format!(
            "inputs of {} for textures made for {}",
            text(render),
            text(made_for)
        ));
    }
    if vectors_size != render {
        return Some(format!(
            "motion vectors of {} for a depth of {}",
            text(vectors_size),
            text(render)
        ));
    }
    if (0..2).any(|i| depth[i] < render[i] || vectors[i] < render[i]) {
        return Some(format!(
            "a depth texture of {} and motion vectors of {} for inputs of {}",
            text(depth),
            text(vectors),
            text(render)
        ));
    }
    None
}

/// One frame of the title's, its textures in [`REST`].
pub(crate) struct Inputs<'a> {
    /// The copies of its depth (with its stencil) and motion vectors.
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    /// Its picture, of `format`.
    pub picture: &'a ID3D12Resource,
    pub format: DXGI_FORMAT,
    /// Where the title's picture is in it, and how much of it it takes, in parts of its size: a window of another shape
    /// has bars beside it.
    pub part: [[f32; 2]; 2],
    pub render: [u32; 2],
    /// The part of the motion vectors in use, and their scale to its pixels.
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
    pub depth_inverted: bool,
    /// Vertical field of view, in radians.
    pub fov: f32,
    /// The frame before this one was not given to the generator.
    pub reset: bool,
}

/// [`Inputs::part`] for a picture that is all of its texture.
pub(crate) const WHOLE: [[f32; 2]; 2] = [[0.0; 2], [1.0; 2]];

/// What the generator is given in the place of the title's, in [`REST`].
pub(crate) struct Given {
    pub depth: ID3D12Resource,
    pub vectors: ID3D12Resource,
    /// To be kept until the list has run.
    pub table: Table,
}

/// A texture the passes write, and the copy of it the generator reads, in [`REST`]; the first then rests in unordered
/// access. Without a copy (`given`) the generator reads the first, which rests in [`REST`] too.
///
/// FSR 3.1 is not given the first: AMD's runtime (3.1.6) makes another, worse frame where a texture it is given is
/// one that shaders may write (`D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS`), whatever use its description names: what
/// comes out from behind an object is smeared. Seen with its own DLL on the software adapter, over the road of the tests
/// without a car: 20,000 of 518,400 pixels differ with the same depth, the same vectors or the same picture in such a
/// texture, against about 800 between two runs alike.
struct Pair {
    written: ID3D12Resource,
    given: Option<ID3D12Resource>,
}

impl Pair {
    fn new(
        device: &ID3D12Device,
        size: [u32; 2],
        format: DXGI_FORMAT,
        copied: bool,
        what: &str,
    ) -> Result<Pair, String> {
        let written = if copied { WRITTEN } else { REST };
        Ok(Pair {
            written: texture(device, size, format, true, written, what)?,
            given: if copied {
                Some(texture(device, size, format, false, REST, what)?)
            } else {
                None
            },
        })
    }

    /// The one the generator reads.
    fn read(&self) -> &ID3D12Resource {
        self.given.as_ref().unwrap_or(&self.written)
    }
}

/// What a frame leaves to the next.
struct Between {
    /// The one of the two brightnesses written next, and whether the other holds the frame before's.
    next: usize,
    valid: bool,
    fov: Option<f32>,
}

/// The passes and textures of one context, for inputs of one size. The caller keeps it, as the context, until the last
/// list that names it has run.
pub(crate) struct Fix {
    to: &'static For,
    device: ID3D12Device,
    root: ID3D12RootSignature,
    pipelines: Vec<ID3D12PipelineState>,
    views: ID3D12DescriptorHeap,
    cpu: usize,
    gpu: u64,
    step: u32,
    tables: Arc<Tables>,
    render: [u32; 2],
    depth: Pair,
    /// Made with the first frame, in its vectors' format.
    vectors: OnceLock<Result<(Pair, DXGI_FORMAT), String>>,
    light: [ID3D12Resource; 2],
    marks: ID3D12Resource,
    /// One row of [`FIGURES`]; these two rest in unordered access.
    car: ID3D12Resource,
    between: Mutex<Between>,
}

// SAFETY: D3D12 objects are free-threaded; what changes is behind a lock.
unsafe impl Send for Fix {}
// SAFETY: as above.
unsafe impl Sync for Fix {}

/// The passes' programs, compiled once for the run.
fn programs() -> Result<&'static [Vec<u8>], String> {
    static CODE: OnceLock<Result<Vec<Vec<u8>>, String>> = OnceLock::new();
    CODE.get_or_init(|| {
        (0..PASSES)
            .map(|pass| {
                crate::host::compile(
                    &format!("#define PASS {pass}\n{SOURCE}"),
                    windows::core::s!("main"),
                    windows::core::s!("cs_5_1"),
                )
                .map_err(|e| format!("its pass {pass} did not compile ({e})"))
            })
            .collect()
    })
    .as_deref()
    .map_err(Clone::clone)
}

fn texture(
    device: &ID3D12Device,
    size: [u32; 2],
    format: DXGI_FORMAT,
    shaders_write: bool,
    state: D3D12_RESOURCE_STATES,
    what: &str,
) -> Result<ID3D12Resource, String> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0].max(1)),
        Height: size[1].max(1),
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: if shaders_write {
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
        } else {
            D3D12_RESOURCE_FLAG_NONE
        },
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made)
    }
    .map_err(|e| format!("{what} could not be made ({e})"))?;
    let made = made.ok_or_else(|| format!("{what} could not be made"))?;
    // (The title's memory is counted on the host device, which is not made for a test's textures.)
    if crate::host::host_if_initialized().is_some() {
        crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, &made);
        crate::residency::set_resource(device, &made, crate::residency::Priority::Critical);
    }
    Ok(made)
}

/// The root signature: the constants, a table of the views and a linear sampler.
fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature, String> {
    let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
        RangeType: kind,
        NumDescriptors: count,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: at,
    };
    let ranges = [
        range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, SRVS, 0),
        range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, TABLE - SRVS, SRVS),
    ];
    let params = [
        crate::host::root_param_constants(0, SETTINGS),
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
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
        MaxLOD: f32::MAX,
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
    // SAFETY: the description points at the live parameters, ranges and sampler; the blob's bytes are used before it is
    // dropped.
    unsafe {
        let mut blob: Option<windows::Win32::Graphics::Direct3D::ID3DBlob> = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)
            .map_err(|e| format!("its root signature ({e})"))?;
        let blob = blob.ok_or("its root signature (no blob)")?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        device
            .CreateRootSignature(0, bytes)
            .map_err(|e| format!("its root signature ({e})"))
    }
}

impl Fix {
    /// The passes and textures for inputs of `render`.
    fn new(device: &ID3D12Device, render: [u32; 2], to: &'static For) -> Result<Fix, String> {
        let root = root_signature(device)?;
        let pipelines = programs()?
            .iter()
            .enumerate()
            .map(|(pass, code)| {
                let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    // SAFETY: a borrowed pointer; the description never releases it.
                    pRootSignature: unsafe { std::mem::transmute_copy(&root) },
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: code.as_ptr().cast(),
                        BytecodeLength: code.len(),
                    },
                    ..Default::default()
                };
                // SAFETY: the description points at the live code and root signature through the call.
                unsafe { device.CreateComputePipelineState(&desc) }
                    .map_err(|e| format!("its pass {pass}'s pipeline ({e})"))
            })
            .collect::<Result<Vec<ID3D12PipelineState>, String>>()?;
        let kind = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        // SAFETY: plain creation.
        let views: ID3D12DescriptorHeap = unsafe {
            device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: kind,
                NumDescriptors: TABLE * TABLES,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        }
        .map_err(|e| format!("its heap ({e})"))?;
        // SAFETY: plain queries of a live heap and device.
        let (cpu, gpu, step) = unsafe {
            (
                views.GetCPUDescriptorHandleForHeapStart().ptr,
                views.GetGPUDescriptorHandleForHeapStart().ptr,
                device.GetDescriptorHandleIncrementSize(kind),
            )
        };
        Ok(Fix {
            to,
            root,
            pipelines,
            views,
            cpu,
            gpu,
            step,
            tables: Tables::new(TABLES, TABLE),
            render,
            depth: Pair::new(
                device,
                render,
                DXGI_FORMAT_R32_FLOAT,
                to.copied,
                "the depth given",
            )?,
            vectors: OnceLock::new(),
            light: [
                texture(
                    device,
                    render,
                    DXGI_FORMAT_R16_FLOAT,
                    true,
                    REST,
                    "a brightness",
                )?,
                texture(
                    device,
                    render,
                    DXGI_FORMAT_R16_FLOAT,
                    true,
                    REST,
                    "a brightness",
                )?,
            ],
            marks: texture(
                device,
                render,
                DXGI_FORMAT_R8_UINT,
                true,
                WRITTEN,
                "the marks",
            )?,
            car: texture(
                device,
                [FIGURES, 1],
                DXGI_FORMAT_R32_UINT,
                true,
                WRITTEN,
                "the car's figures",
            )?,
            between: Mutex::new(Between {
                next: 0,
                valid: false,
                fov: None,
            }),
            device: device.clone(),
        })
    }

    /// Records on `list` the depth and motion vectors the generator is to be given for `f`. None: `f`'s own are to be
    /// given, for a reason said once.
    pub(crate) fn record(&self, list: &ID3D12GraphicsCommandList, f: &Inputs) -> Option<Given> {
        match self.recorded(list, f) {
            Ok(given) => Some(given),
            Err(why) => {
                self.miss();
                static SAID: std::sync::Once = std::sync::Once::new();
                let name = self.to.name;
                SAID.call_once(|| {
                    tracing::warn!(
                        "{name}: frames go on without the player's car set apart: {why} (said once)"
                    );
                });
                None
            }
        }
    }

    /// The next frame finds no brightness of this one.
    fn miss(&self) {
        self.between.lock().unwrap_or_else(|e| e.into_inner()).valid = false;
    }

    fn recorded(&self, list: &ID3D12GraphicsCommandList, f: &Inputs) -> Result<Given, String> {
        // SAFETY: live resources.
        let (depth_desc, vectors_desc) = unsafe { (f.depth.GetDesc(), f.vectors.GetDesc()) };
        let dims = |d: &D3D12_RESOURCE_DESC| [u32::try_from(d.Width).unwrap_or(u32::MAX), d.Height];
        if let Some(why) = unfit(
            self.render,
            f.render,
            f.vectors_size,
            dims(&depth_desc),
            dims(&vectors_desc),
        ) {
            return Err(why);
        }
        let [depth_format, stencil_format] = planes(depth_desc.Format)
            .ok_or_else(|| format!("the depth (format {}) has no stencil", depth_desc.Format.0))?;
        let motion = motion_format(vectors_desc.Format)
            .ok_or_else(|| format!("motion vectors of format {}", vectors_desc.Format.0))?;
        let (vectors, made_as) = self
            .vectors
            .get_or_init(|| {
                Pair::new(
                    &self.device,
                    self.render,
                    motion,
                    self.to.copied,
                    "the motion vectors given",
                )
                .map(|t| (t, motion))
            })
            .as_ref()
            .map_err(Clone::clone)?;
        if *made_as != motion {
            return Err(format!(
                "motion vectors of format {} after {}",
                motion.0, made_as.0
            ));
        }
        let table = self
            .tables
            .take()
            .ok_or("every table of views is still named by a list under way")?;

        let mut between = self.between.lock().unwrap_or_else(|e| e.into_inner());
        let valid = between.valid && !f.reset;
        let settings = Settings {
            size: self.render,
            motion_scale: f.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v }),
            depth_inverted: u32::from(f.depth_inverted),
            before_valid: u32::from(valid),
            picture_linear: u32::from(
                crate::mvfg::read_format(f.format) == DXGI_FORMAT_R16G16B16A16_FLOAT,
            ),
            zoom: zoom(between.fov.filter(|_| !f.reset), f.fov),
            picture_at: f.part[0],
            picture_part: f.part[1],
            road_least_px: {
                let [pixels, share] = self.to.road_least;
                pixels + share * self.render[1] as f32
            },
            whole: u32::from(self.to.whole),
        };
        let (now, before) = (&self.light[between.next], &self.light[1 - between.next]);

        let place = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.cpu + ((table.first + at) * self.step) as usize,
        };
        let srv = |resource: &ID3D12Resource, format: DXGI_FORMAT, plane: u32, at: u32| {
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                        PlaneSlice: plane,
                        ..Default::default()
                    },
                },
            };
            // SAFETY: a live resource and a place of our heap no list under way names.
            unsafe {
                self.device
                    .CreateShaderResourceView(resource, Some(&desc), place(at))
            };
        };
        let uav = |resource: &ID3D12Resource, format: DXGI_FORMAT, at: u32| {
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_UAV {
                        MipSlice: 0,
                        PlaneSlice: 0,
                    },
                },
            };
            // SAFETY: as above.
            unsafe {
                self.device.CreateUnorderedAccessView(
                    resource,
                    None::<&ID3D12Resource>,
                    Some(&desc),
                    place(at),
                )
            };
        };
        srv(f.depth, stencil_format, 1, 0);
        srv(f.vectors, motion, 0, 1);
        srv(f.depth, depth_format, 0, 2);
        srv(f.picture, crate::mvfg::read_format(f.format), 0, 3);
        srv(before, DXGI_FORMAT_R16_FLOAT, 0, 4);
        uav(&self.depth.written, DXGI_FORMAT_R32_FLOAT, 5);
        uav(&vectors.written, motion, 6);
        uav(now, DXGI_FORMAT_R16_FLOAT, 7);
        uav(&self.marks, DXGI_FORMAT_R8_UINT, 8);
        uav(&self.car, DXGI_FORMAT_R32_UINT, 9);

        let pairs = [&self.depth, vectors];
        let behind = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            ..Default::default()
        };
        let groups = self.render.map(|side| side.div_ceil(8));
        // SAFETY: an open list; our heap, root signature and pipelines; every texture in its state of rest and left in
        // it; all kept by the caller until the list has run.
        unsafe {
            list.ResourceBarrier(&[transition(now, REST, WRITTEN)]);
            if !self.to.copied {
                list.ResourceBarrier(&pairs.map(|p| transition(&p.written, REST, WRITTEN)));
            }
            list.SetDescriptorHeaps(&[Some(self.views.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetComputeRoot32BitConstants(0, SETTINGS, (&raw const settings).cast(), 0);
            list.SetComputeRootDescriptorTable(
                1,
                D3D12_GPU_DESCRIPTOR_HANDLE {
                    ptr: self.gpu + u64::from(table.first * self.step),
                },
            );
            for (pass, [x, y]) in [
                (START, [1, 1]),
                (FIND, groups),
                (GATHER, groups),
                (SETTLE, [1, 1]),
                (CAR, groups),
                (STAY, groups),
                (GIVE, groups),
            ] {
                list.SetPipelineState(&self.pipelines[pass]);
                list.Dispatch(x, y, 1);
                list.ResourceBarrier(std::slice::from_ref(&behind));
            }
            const FROM: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_COPY_SOURCE;
            const TO: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_COPY_DEST;
            list.ResourceBarrier(&[transition(now, WRITTEN, REST)]);
            for Pair { written, given } in pairs {
                let Some(given) = given else {
                    list.ResourceBarrier(&[transition(written, WRITTEN, REST)]);
                    continue;
                };
                list.ResourceBarrier(&[
                    transition(written, WRITTEN, FROM),
                    transition(given, REST, TO),
                ]);
                list.CopyResource(given, written);
                list.ResourceBarrier(&[
                    transition(written, FROM, WRITTEN),
                    transition(given, TO, REST),
                ]);
            }
        }
        *between = Between {
            next: 1 - between.next,
            valid: true,
            fov: Some(f.fov),
        };
        Ok(Given {
            depth: self.depth.read().clone(),
            vectors: vectors.read().clone(),
            table,
        })
    }
}

#[cfg(test)]
mod tests;
