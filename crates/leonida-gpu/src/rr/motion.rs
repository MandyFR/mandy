//! Motion vectors of what the title's reflections show, for DLSS Ray Reconstruction
//! (`GBuffer.SpecularMvec`, a `RG16F` texture at the render size, in the units of the title's own):
//! what is seen in a wet road or in water does not move with the road or the water. Without them the
//! reflection is taken from the frame before where its surface was, and smears while the camera
//! moves. On by default (`LEONIDA_RR_SPECULAR_MOTION`), with ray reconstruction and how far the
//! reflections' rays went ([`super::hit`]) alone.
//!
//! The pass (`motion.hlsl`) goes by the guides the decode and the water's overlay just wrote, the
//! title's depth and vectors, and the cameras of this upscale and of the one the feature last had.
//! It takes a surface for a flat mirror, which a road, a pane and the sea at a distance are. A
//! pixel has the title's own vector where that is not so or not known: a rough surface, one that
//! moves by itself, what glass hides, no distance; and all of them on a frame that follows none.
//!
//! What is left out: motion vectors with jitter or at the output's size, and a depth that is not
//! inverted (the title has none of these).
//!
//! Adapted from a GPL-3.0 port (see docs/credits.md).

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use super::decode::{self, Decoded};
use super::hit;
use super::pool::Kind;
use super::water;
use crate::dlssfg::View;
use crate::host::HostList;

/// Root constants of the pass, and views in a heap of it: seven inputs, two outputs.
const CONSTANTS: usize = 24;
const VIEWS: u32 = 9;
/// The pass's `have`.
const SCENE_RAYS: u32 = 1;
const WATER_RAYS: u32 = 2;
const WATER: u32 = 4;
const CAMERAS: u32 = 8;
/// Only of the shader made for the check: a pixel in every 16 by 16 is written for it.
const SAMPLES: u32 = 16;

/// `LEONIDA_RR_SPECULAR_MOTION`: on unless `0`, `off`, `false` or `no`. Read once.
pub(super) fn switch_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::switch(std::env::var("LEONIDA_RR_SPECULAR_MOTION").ok().as_deref(), true)) && hit::switch_on()
}

/// Ray reconstruction is asked for with the switch on: the evaluations set the vectors (null where
/// a frame has none).
static ARMED: AtomicBool = AtomicBool::new(false);

/// Whether `crate::dlss` has anything to do here: one relaxed load.
#[inline(always)]
pub(crate) fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// Ray reconstruction was asked for (`on`) or not any more, or failed.
pub(super) fn arm(on: bool) {
    let on = on && switch_on();
    if ARMED.swap(on, Relaxed) != on {
        if on {
            tracing::info!(
                "DLSS Ray Reconstruction: motion vectors of what the reflections show are asked for (LEONIDA_RR_SPECULAR_MOTION)"
            );
        } else {
            idle();
        }
    }
}

static OUTPUT: hit::HeldTarget = Mutex::new(None);

/// Ray reconstruction does not answer: the texture goes, once the lists that name it have run.
pub(super) fn idle() {
    let old = OUTPUT.lock().unwrap_or_else(|e| e.into_inner()).take();
    drop(old);
}

/// The pass's shader, with what the check asks of it ([`super::check`]) or without.
fn source(check: bool) -> String {
    format!("#define CHECK {}\n{}{}", u32::from(check), water::STANDS_HLSL, include_str!("motion.hlsl"))
}

/// The pass, made behind the decode pass's on its thread and only with the switch on.
static MADE: OnceLock<Option<decode::Pass>> = OnceLock::new();

/// Makes the pass (on the decode pass's thread).
pub(super) fn make() {
    let _ = MADE.set((|| {
        let host = crate::host::host()?;
        let code = crate::host::compile(&source(super::check::on()), s!("image_vectors"), s!("cs_5_1"))
            .inspect_err(|e| tracing::warn!(error = %e, "DLSS Ray Reconstruction: the pass for the reflections' motion did not compile"))
            .ok()?;
        decode::build(&host.device, &code)
            .inspect_err(|e| tracing::warn!(error = %e, "DLSS Ray Reconstruction: the pass for the reflections' motion was not made"))
            .ok()
    })());
}

static HEAPS: Mutex<decode::Heaps> = Mutex::new(decode::Heaps::new());
static NEXT_HEAP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// What an evaluation gives the pass besides the guides.
pub(crate) struct Inputs<'a> {
    /// The title's depth and motion vectors, readable by a compute shader.
    pub(crate) depth: &'a ID3D12Resource,
    pub(crate) vectors: &'a ID3D12Resource,
    /// The title's mask of what is seen through glass, readable by a compute shader.
    pub(crate) glass: Option<&'a ID3D12Resource>,
    /// The title's vectors to render pixels.
    pub(crate) to_pixels: [f32; 2],
    /// Its depth is inverted, and its vectors have no jitter and the render size.
    pub(crate) as_known: bool,
    pub(crate) camera: &'a View,
    /// The camera of the feature's last evaluation, where this one goes on from it.
    pub(crate) before: Option<View>,
}

/// From a point of `now`'s camera (with 1, or with 0 a direction) to the axes of `before`'s: a row
/// each for right, up and back. The ways between the eyes and not the eyes themselves: the map is
/// kilometres wide, and half a millimetre is all that single precision has left there.
fn from_now_to(before: &View, now: &View) -> [[f32; 4]; 3] {
    std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let of = |k: usize| if j == 3 { now.to_world[3][k] - before.to_world[3][k] } else { now.to_world[j][k] };
            (0..3).map(|k| before.to_world[i][k] * of(k)).sum::<f64>() as f32
        })
    })
}

/// The pass's root constants.
fn constants(size: [u32; 2], have: u32, to_pixels: [f32; 2], now: &View, before: Option<&View>) -> [u32; CONSTANTS] {
    let mut words = [0; CONSTANTS];
    words[..2].copy_from_slice(&size);
    words[2] = have;
    // (A scale of 0 stands for none: `crate::dlss` gives NGX 1 for it.)
    let to_pixels = to_pixels.map(|s| if s == 0.0 { 1.0 } else { s });
    let Some(before) = before.filter(|_| to_pixels.iter().all(|s| s.is_finite())) else { return words };
    words[2] |= CAMERAS;
    let lens = |view: &View| [view.to_clip[0][0] as f32, view.to_clip[1][1] as f32];
    let pairs = [to_pixels, [now.to_clip[2][2] as f32, now.to_clip[3][2] as f32], lens(now), lens(before)];
    let rows = from_now_to(before, now);
    for (word, value) in words[4..].iter_mut().zip(pairs.iter().flatten().chain(rows.iter().flatten())) {
        *word = value.to_bits();
    }
    words
}

/// The format a shader reads the title's motion vectors through, if they are ones the pass knows.
pub(super) fn vector_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R16G16_TYPELESS | DXGI_FORMAT_R16G16_FLOAT => Some(DXGI_FORMAT_R16G16_FLOAT),
        DXGI_FORMAT_R32G32_TYPELESS | DXGI_FORMAT_R32G32_FLOAT => Some(DXGI_FORMAT_R32G32_FLOAT),
        _ => None,
    }
}

/// The format a shader reads the title's mask through, if it is one the pass knows.
fn mask_format(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R8_TYPELESS | DXGI_FORMAT_R8_UNORM => Some(DXGI_FORMAT_R8_UNORM),
        DXGI_FORMAT_R16_UNORM | DXGI_FORMAT_R16_FLOAT | DXGI_FORMAT_R32_FLOAT => Some(format),
        _ => None,
    }
}

/// The description of `texture`, if a pass of ours can read it by the render's pixels.
fn covering(texture: &ID3D12Resource, size: [u32; 2]) -> Option<D3D12_RESOURCE_DESC> {
    // SAFETY: a live texture's description.
    let desc = unsafe { texture.GetDesc() };
    let covers = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.DepthOrArraySize == 1
        && desc.SampleDesc.Count == 1
        && !desc.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
        && desc.Width >= u64::from(size[0])
        && desc.Height >= size[1];
    covers.then_some(desc)
}

/// After the decode of a frame into `guides` on `list` and its water's overlay: writes the motion of
/// what the reflections show, for NGX, into `guides`. Nothing (and no work) with the switch off, or
/// for a frame without the reflections' distances. Leaves the list's heaps, root signature and
/// pipeline changed, as the decode does.
pub(crate) fn record(list: &HostList, guides: &mut Decoded, inputs: &Inputs<'_>) {
    if !armed() || guides.hit.is_none() {
        return;
    }
    match write(list, guides, inputs) {
        Ok(vectors) => {
            guides.motion = Some(vectors);
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::info!(
                    glass = inputs.glass.is_some(),
                    "DLSS Ray Reconstruction: motion vectors of what the reflections show are given (LEONIDA_RR_SPECULAR_MOTION)"
                );
            }
        }
        Err(why) => {
            static SAID: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
            let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
            if !said.contains(&why) {
                said.push(why);
                tracing::info!("DLSS Ray Reconstruction: a frame's reflections move with their surfaces: {why} (said once)");
            }
        }
    }
}

fn write(list: &HostList, guides: &Decoded, inputs: &Inputs<'_>) -> Result<std::sync::Arc<hit::Target>, &'static str> {
    if !inputs.as_known {
        return Err("the title's depth or motion vectors are not as the pass knows them");
    }
    let went = &guides.hit.as_ref().ok_or("there is no distance")?.texture;
    let pass = MADE.get().and_then(Option::as_ref).ok_or("the pass is not made (yet)")?;
    let size = guides.size();
    let depth = covering(inputs.depth, size).and_then(|d| hit::depth_view_format(d.Format));
    let depth = depth.ok_or("the scene's depth is smaller than the scene or cannot be read")?;
    let vectors = covering(inputs.vectors, size).and_then(|d| vector_format(d.Format));
    let vectors = vectors.ok_or("the title's motion vectors are smaller than the scene or cannot be read")?;
    let glass = inputs.glass.and_then(|g| Some((g, mask_format(covering(g, size)?.Format)?)));
    let host = crate::host::host().ok_or("no host device")?;
    let device = &host.device;
    let kind = Kind { size, format: DXGI_FORMAT_R16G16_FLOAT };
    let output =
        hit::target(&OUTPUT, device, kind, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS).ok_or("no texture for them")?;
    let heap = decode::take_heap(device, &HEAPS, &NEXT_HEAP, VIEWS)?;
    let water = guides.water.as_ref().map(|water| &water.of);
    let have = [(guides.given.scene().is_some(), SCENE_RAYS), (guides.given.water().is_some(), WATER_RAYS), (water.is_some(), WATER)]
        .iter()
        .fold(0, |have, (there, bit)| if *there { have | bit } else { have });
    let mut words = constants(size, have, inputs.to_pixels, inputs.camera, inputs.before.as_ref());
    // (Made for this list alone, once a second, with the check on.)
    let samples = super::check::wants_pixels().then(|| check_texture(device, size)).flatten();
    if samples.is_some() {
        words[2] |= SAMPLES;
    }
    let views: [(Option<&ID3D12Resource>, DXGI_FORMAT); 7] = [
        (Some(&guides.normal_roughness), DXGI_FORMAT_R16G16B16A16_FLOAT),
        (Some(inputs.depth), depth),
        (Some(inputs.vectors), vectors),
        (Some(went), DXGI_FORMAT_R16_FLOAT),
        (water.map(|w| &w.surface), water::SURFACE_FORMAT),
        (water.map(|w| &w.depth), water::DEPTH_FORMAT),
        (glass.map(|g| g.0), glass.map_or(DXGI_FORMAT_R8_UNORM, |g| g.1)),
    ];
    crate::cardzones::own(list, "layer: Ray Reconstruction's motion of reflections");
    let l = &list.list;
    let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    // SAFETY: an open list; views (null ones for what the frame has not) of live textures, which
    // the list holds, in a heap no frame in flight reads (taken in turn); the output goes from READ
    // to unordered access and back; the guides are in READ since the passes that wrote them.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let cpu = heap.GetCPUDescriptorHandleForHeapStart();
        let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
        for (i, (texture, format)) in views.into_iter().enumerate() {
            device.CreateShaderResourceView(texture, Some(&decode::srv(format)), at(i));
        }
        for (i, (texture, format)) in
            [(Some(&output.texture), DXGI_FORMAT_R16G16_FLOAT), (samples.as_ref(), DXGI_FORMAT_R32G32_FLOAT)].into_iter().enumerate()
        {
            device.CreateUnorderedAccessView(texture, None::<&ID3D12Resource>, Some(&decode::uav(format)), at(7 + i));
        }
        l.ResourceBarrier(&[crate::host::transition(&output.texture, decode::READ, unordered)]);
        l.SetDescriptorHeaps(&[Some(heap.clone())]);
        l.SetComputeRootSignature(&pass.root);
        l.SetPipelineState(&pass.pso);
        l.SetComputeRoot32BitConstants(0, CONSTANTS as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
        l.Dispatch(size[0].div_ceil(decode::GROUP), size[1].div_ceil(decode::GROUP), 1);
        l.ResourceBarrier(&[crate::host::transition(&output.texture, unordered, decode::READ)]);
    }
    if let Some(samples) = &samples {
        super::check::read(list, device, samples);
    }
    list.keep(&heap);
    list.keep(inputs.depth);
    list.keep(inputs.vectors);
    if let Some((glass, _)) = glass {
        list.keep(glass);
    }
    list.hold(Box::new(output.clone()));
    Ok(output)
}

/// The texture the pass writes a pixel in every 16 by 16 to, for the check.
fn check_texture(device: &ID3D12Device, size: [u32; 2]) -> Option<ID3D12Resource> {
    let size = size.map(|side| side.div_ceil(super::check::EVERY));
    let kind = Kind { size, format: DXGI_FORMAT_R32G32_FLOAT };
    hit::texture(device, kind, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)
}

#[cfg(test)]
mod tests {
    use super::super::software::{to_half, warp};
    use super::*;
    use crate::dlssfg::Camera;

    /// A camera at `at`, turned by `yaw` about the vertical (y), of a square picture 90 degrees wide.
    fn eye(at: [f32; 3], yaw: f32) -> View {
        let (s, c) = yaw.sin_cos();
        let camera = Camera {
            matrix: [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [at[0], at[1], at[2], 1.0]],
            near: 0.1,
            far: 500.0,
            fov_degrees: 90.0,
            aspect: 1.0,
        };
        View::of_dispatch(&camera, [500.0, 0.1], std::f32::consts::FRAC_PI_2, true).expect("a camera")
    }

    /// Where the camera before had the thing now seen at the middle of the picture `far` metres away
    /// (`None`: nothing there), in clip units to the right.
    fn before_of(now: &View, before: &View, far: Option<f32>) -> f32 {
        let point = far.map_or([0.0, 0.0, -1.0, 0.0], |z| [0.0, 0.0, -z, 1.0]);
        let [x, _, back] = from_now_to(before, now).map(|row| row.iter().zip(point).map(|(a, b)| a * b).sum::<f32>());
        x / -back
    }

    #[test]
    fn an_image_moves_by_its_own_depth_when_the_eye_moves_and_by_none_when_it_turns() {
        let still = eye([4000.0, 10.0, -2500.0], 0.0);
        assert_eq!(before_of(&still, &still, Some(5.0)), 0.0);
        let moved = eye([4001.0, 10.0, -2500.0], 0.0);
        // A metre to the right: a mirror 2 m away was half the picture's half to the right, what it
        // shows from 3 m on a fifth, and the sky in it where it is.
        assert!((before_of(&moved, &still, Some(2.0)) - 0.5).abs() < 1e-6);
        assert!((before_of(&moved, &still, Some(5.0)) - 0.2).abs() < 1e-6);
        assert_eq!(before_of(&moved, &still, None), 0.0);
        let turned = eye([4000.0, 10.0, -2500.0], std::f32::consts::FRAC_PI_4);
        let all = [Some(2.0), Some(50.0), None].map(|far| before_of(&turned, &still, far));
        assert!(all.iter().all(|x| (x + 1.0).abs() < 1e-5), "{all:?}: an eighth of a turn, whatever the depth");
    }

    #[test]
    fn small_steps_far_from_the_map_s_middle_are_kept() {
        let before = eye([5000.0, 0.0, 0.0], 0.0);
        let mut now = before;
        now.to_world[3][0] += 0.000_1;
        assert!((from_now_to(&before, &now)[0][3] - 0.000_1).abs() < 1e-9, "a tenth of a millimetre");
    }

    #[test]
    fn a_frame_that_follows_none_has_no_cameras() {
        let now = eye([0.0; 3], 0.0);
        let words = constants([8, 8], SCENE_RAYS, [1.0; 2], &now, None);
        assert_eq!((words[2], &words[4..]), (SCENE_RAYS, &[0; 20][..]));
        assert_eq!(constants([8, 8], 0, [f32::NAN, 1.0], &now, Some(&now))[2], 0, "vectors of no known scale");
        // (No scale is 1, as NGX gets it.)
        let words = constants([8, 8], WATER, [0.0, -2.0], &now, Some(&now));
        assert_eq!((words[2], words[4..6].to_vec()), (WATER | CAMERAS, [1.0f32, -2.0].map(f32::to_bits).to_vec()));
    }

    #[test]
    fn the_shader_compiles_and_its_constants_are_in_order() {
        for check in [false, true] {
            if let Err(e) = crate::host::compile(&source(check), s!("image_vectors"), s!("cs_5_1")) {
                panic!("check {check}: {e}");
            }
        }
        let text = source(true);
        let order = ["uint2 size;", "uint have;", "float2 to_pixels;", "float2 depth;", "float2 lens;", "float2 lens_before;"];
        let places: Vec<_> = order.iter().map(|m| text.find(m).unwrap_or_else(|| panic!("{m}"))).collect();
        assert!(places.is_sorted());
        for (name, bit) in
            [("SCENE_RAYS", SCENE_RAYS), ("WATER_RAYS", WATER_RAYS), ("WATER", WATER), ("CAMERAS", CAMERAS), ("SAMPLES", SAMPLES)]
        {
            assert!(text.lines().any(|line| line == format!("#define {name} {bit}u")), "{name}");
        }
    }

    /// A band of the picture below, 8 rows of a surface that faces the camera.
    #[derive(Clone, Copy)]
    struct Band {
        /// Its depth: another in each band, so that none counts for its neighbour's mean.
        z: f32,
        rough: f32,
        /// The rays' distance in even columns and in odd ones.
        went: [f32; 2],
        /// The title's vector across, in units of half a pixel.
        own: f32,
        glass: u8,
        /// Water 1 m in front of the surface, whose own vectors and mask are above.
        water: bool,
    }

    const WIDE: u32 = 16;

    /// The pass over `bands` on the software adapter, the camera a metre further right than before:
    /// the vectors across in the middle columns (7 and 8) of each band, in render pixels.
    fn run(bands: &[Band], have: u32, before: Option<View>) -> Option<Vec<[f32; 2]>> {
        Some(run_checked(bands, have, before)?.0)
    }

    /// [`run`], and what the pass writes for the check where `have` asks for it.
    #[allow(clippy::type_complexity)] // the two outputs
    fn run_checked(bands: &[Band], have: u32, before: Option<View>) -> Option<(Vec<[f32; 2]>, Vec<[f32; 4]>)> {
        let size = [WIDE, 8 * bands.len() as u32];
        let mut gpu = warp()?;
        let code = crate::host::compile(&source(true), s!("image_vectors"), s!("cs_5_1")).unwrap();
        let pass = decode::build(&gpu.device, &code).unwrap();
        let now = eye([1.0, 0.0, 0.0], 0.0);
        let (a, b) = (now.to_clip[2][2] as f32, now.to_clip[3][2] as f32);
        let value = |z: f32| b / z - a;
        let each = |bytes: &dyn Fn(u32, &Band) -> Vec<u8>| -> Vec<u8> {
            (0..size[0] * size[1]).flat_map(|i| bytes(i % WIDE, &bands[(i / WIDE / 8) as usize])).collect()
        };
        let halves = |v: &[f32]| v.iter().flat_map(|v| to_half(*v).to_le_bytes()).collect::<Vec<u8>>();
        let (rgba, float, two) = (DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R16G16_FLOAT);
        let normal = gpu.input(size, rgba, 8, &each(&|_, b| halves(&[0.0, 0.0, 1.0, b.rough])));
        let depth = gpu.input(size, float, 4, &each(&|_, b| value(b.z).to_le_bytes().to_vec()));
        let vectors = gpu.input(size, two, 4, &each(&|_, b| halves(&[b.own, 0.0])));
        let went = gpu.input(size, DXGI_FORMAT_R16_FLOAT, 2, &each(&|x, b| halves(&[b.went[(x % 2) as usize]])));
        let surface = gpu.input(size, water::SURFACE_FORMAT, 4, &each(&|_, b| vec![0, 8, 0x80, if b.water { 5 } else { 0 }]));
        let deep = gpu.input(size, float, 4, &each(&|_, b| value(b.z - 1.0).to_le_bytes().to_vec()));
        let glass = gpu.input(size, DXGI_FORMAT_R8_UNORM, 1, &each(&|_, b| vec![b.glass]));
        let inputs = [
            (Some(&normal), rgba),
            (Some(&depth), float),
            (Some(&vectors), two),
            (Some(&went), DXGI_FORMAT_R16_FLOAT),
            (Some(&surface), water::SURFACE_FORMAT),
            (Some(&deep), float),
            (Some(&glass), DXGI_FORMAT_R8_UNORM),
        ];
        // Half a pixel a unit.
        let words = constants(size, have, [0.5, 0.5], &now, before.as_ref());
        let outputs = [two, DXGI_FORMAT_R32G32_FLOAT];
        let mut written = gpu.dispatch(&pass, &words, size, &inputs, &outputs);
        let samples = written.pop()?;
        let middle = |band: usize| [7, 8].map(|x| written[0][(band * 8 + 4) * WIDE as usize + x][0] * 0.5);
        Some(((0..bands.len()).map(middle).collect(), samples))
    }

    /// Render pixels across of what is `far` metres away, for a metre of the eye.
    fn pixels(far: f32) -> f32 {
        WIDE as f32 / 2.0 / far
    }

    #[test]
    fn on_the_software_adapter_a_reflection_moves_by_its_own_depth_where_that_is_known() {
        const FAR: f32 = 65504.0;
        const BLURRED: f32 = 0.550_781_25;
        let have = SCENE_RAYS | WATER_RAYS | WATER;
        // A road as the title has it: a mirror 2 m away, its own vector that of the camera's step (4 pixels).
        let road = Band { z: 2.0, rough: 0.125, went: [3.0; 2], own: 8.0, glass: 0, water: false };
        let at = |z: f32| Band { z, own: 2.0 * pixels(z), ..road };
        let bands = [
            road,
            Band { went: [FAR; 2], ..at(3.2) },
            // Rough, half blurred, lost under glass, no ray.
            Band { rough: 0.75, ..at(4.0) },
            Band { rough: BLURRED, ..at(1.6) },
            Band { glass: 200, ..at(2.56) },
            Band { went: [0.0; 2], ..at(1.28) },
            // It moves by itself: two pixels off, and one pixel off.
            Band { own: 2.0 * pixels(2.0) + 4.0, ..road },
            Band { own: 2.0 * pixels(8.0) + 2.0, ..at(8.0) },
            // Of the rays around it some found nothing: the mean of one over the depths.
            Band { went: [3.0, FAR], ..at(6.4) },
            // Water 1 m in front of a ground whose vector and mask are not its own.
            Band { water: true, glass: 200, own: -30.0, ..at(3.0) },
        ];
        let Some(got) = run(&bands, have, Some(eye([0.0; 3], 0.0))) else {
            eprintln!("no WARP adapter: not tested");
            return;
        };
        let near = |band: usize, want: [f32; 2]| {
            for (got, want) in got[band].iter().zip(want) {
                assert!((got - want).abs() < 0.02, "band {band}: {got}, not {want}");
            }
        };
        // The depth of the image of what a ray found 3 m from a surface at `z`: that much further along
        // the line of view, which leaves the middle up and down with the band.
        let image = |band: usize, z: f32| {
            let up = 1.0 - (band * 8) as f32 * 2.0 / (8 * bands.len()) as f32 - 9.0 / (8 * bands.len()) as f32;
            z + 3.0 / (1.0 + 0.0625f32.powi(2) + up.powi(2)).sqrt()
        };
        near(0, [pixels(image(0, 2.0)); 2]);
        near(1, [0.0; 2]);
        near(2, [pixels(4.0); 2]);
        let titles = (BLURRED - 0.45) / 0.2;
        near(3, [pixels(image(3, 1.6)) * (1.0 - titles) + pixels(1.6) * titles; 2]);
        near(4, [pixels(2.56); 2]);
        near(5, [pixels(1.28); 2]);
        near(6, [pixels(2.0) + 2.0; 2]);
        near(7, [(pixels(image(7, 8.0)) + pixels(8.0) + 1.0) / 2.0; 2]);
        // Of the five columns around one, three are of its own kind.
        near(8, [pixels(image(8, 6.4)) * 0.4, pixels(image(8, 6.4)) * 0.6]);
        near(9, [pixels(image(9, 2.0)); 2]);
        // Without the camera before, or the rays of one of the two: the title's own.
        let own = run(&bands, have, None).unwrap();
        for (band, own) in bands.iter().zip(own) {
            assert!(own.iter().all(|v| (v - band.own * 0.5).abs() < 1e-3), "{own:?}");
        }
        let dry = run(&bands, SCENE_RAYS | WATER, Some(eye([0.0; 3], 0.0))).unwrap();
        assert!((dry[0][0] - pixels(image(0, 2.0))).abs() < 0.02 && dry[9] == [-15.0; 2], "{dry:?}");
        let wet = run(&bands, WATER_RAYS | WATER, Some(eye([0.0; 3], 0.0))).unwrap();
        assert!((wet[9][0] - pixels(image(9, 2.0))).abs() < 0.02 && (wet[0][0] - 4.0).abs() < 1e-3, "{wet:?}");
    }

    #[test]
    fn on_the_software_adapter_the_check_s_pixels_say_what_is_there_and_what_was_moved() {
        // Pixels (0, 0), (0, 16), .. are looked at: the first row of every other band.
        let dry = Band { z: 2.0, rough: 0.125, went: [3.0; 2], own: 8.0, glass: 0, water: false };
        let bands = [
            dry,
            dry,
            Band { rough: 0.75, z: 4.0, ..dry },
            dry,
            Band { water: true, glass: 255, z: 3.0, ..dry },
            dry,
            // (Its own vector is not the camera's step at this depth.)
            Band { z: 8.0, ..dry },
            dry,
        ];
        let have = SCENE_RAYS | WATER_RAYS | WATER | SAMPLES;
        let Some((_, seen)) = run_checked(&bands, have, Some(eye([0.0; 3], 0.0))) else {
            eprintln!("no WARP adapter: not tested");
            return;
        };
        let two: Vec<[f32; 2]> = (0..4).map(|row| seen[row * WIDE as usize]).map(|p| [p[0], p[1]]).collect();
        assert_eq!(two, [[-1.0, 1.0], [-2.0, 0.0], [1.0, 1.0], [-1.0, 0.0]]);
        // Not asked for, nothing is written.
        let (_, seen) = run_checked(&bands, have & !SAMPLES, Some(eye([0.0; 3], 0.0))).unwrap();
        assert_eq!(seen[0][..2], [0.25; 2]);
    }

    #[test]
    fn formats_the_pass_does_not_know_are_refused() {
        assert_eq!(vector_format(DXGI_FORMAT_R16G16_TYPELESS), Some(DXGI_FORMAT_R16G16_FLOAT));
        assert_eq!(vector_format(DXGI_FORMAT_R16G16_UNORM), None);
        assert_eq!(mask_format(DXGI_FORMAT_R8_TYPELESS), Some(DXGI_FORMAT_R8_UNORM));
        assert_eq!(mask_format(DXGI_FORMAT_R8G8B8A8_UNORM), None);
    }
}
