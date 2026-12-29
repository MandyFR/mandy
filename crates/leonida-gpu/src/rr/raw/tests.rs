//! The passes on the software adapter, with textures filled by hand; and that nothing is made or held
//! while the reflections are not raw.

use super::passes::{INPUTS, OUTPUTS, TEXTURES, WORDS, describe};
use super::textures::Textures;
use super::*;
use crate::rr::pool::Kind;
use crate::rr::software::{Gpu, half, pack_normal, to_half, warp};

const UNORDERED: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
/// Light the title packed, that no pass here writes.
const BEFORE: u32 = 0xDEAD_BEEF;
/// (1, 1, 1) and (4, 4, 4) as the title packs them.
const ONE: u32 = 0x8402_0100;
const FOUR: u32 = 0x9402_0100;

fn u32s(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
    values.into_iter().flat_map(u32::to_le_bytes).collect()
}

fn f32s(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    u32s(values.into_iter().map(f32::to_bits))
}

fn halves(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    values.into_iter().flat_map(|v| to_half(v).to_le_bytes()).collect()
}

/// Four channels of single precision: what the samples and the guides are made of here.
fn colours(values: impl IntoIterator<Item = [f32; 4]>) -> Vec<u8> {
    f32s(values.into_iter().flatten())
}

/// A texture a pass writes, holding `bytes` before it.
fn output(gpu: &mut Gpu, size: [u32; 2], format: DXGI_FORMAT, bpp: usize, bytes: &[u8]) -> ID3D12Resource {
    let from = gpu.input(size, format, bpp, bytes);
    let to = gpu.texture(size, format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_DEST);
    // SAFETY: an open list of ours; two textures of ours of one shape, kept to the run by the caller
    // (`to`) and by the list's bracket below (`from` is leaked: a test's).
    unsafe {
        gpu.list.ResourceBarrier(&[crate::host::transition(&from, decode::READ, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        gpu.list.CopyResource(&to, &from);
        gpu.list.ResourceBarrier(&[crate::host::transition(&to, D3D12_RESOURCE_STATE_COPY_DEST, UNORDERED)]);
    }
    std::mem::forget(from);
    to
}

struct Passes([decode::Pass; passes::ALL.len()]);

impl Passes {
    /// Records `of` over `size` pixels into the list of `gpu`.
    fn run(
        &self,
        gpu: &mut Gpu,
        of: Of,
        size: [u32; 2],
        words: [u32; WORDS],
        reads: &[(&ID3D12Resource, DXGI_FORMAT)],
        numbers: Option<&Numbers>,
        writes: &[(&ID3D12Resource, DXGI_FORMAT)],
    ) {
        assert!(reads.len() <= TEXTURES);
        let run = Run {
            of,
            size,
            words,
            reads: std::array::from_fn(|i| reads.get(i).map(|r| (r.0, decode::srv(r.1)))),
            bytes: numbers.map_or([None; 3], Numbers::read),
            writes: std::array::from_fn(|i| writes.get(i).copied()),
            ours: &[],
            resting: hit::REST,
        };
        self.record(gpu, &run);
    }

    fn record(&self, gpu: &mut Gpu, run: &Run<'_>) {
        let (of, size) = (run.of, run.size);
        let pass = &self.0[passes::ALL.iter().position(|&o| o == of).unwrap()];
        let groups = size.map(|side| side.div_ceil(of.group()));
        // SAFETY: an open list of ours; views of live textures in a heap that is leaked, so that it
        // outlives the run.
        unsafe {
            let heap = gpu
                .device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: (INPUTS + OUTPUTS) as u32,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            describe(&gpu.device, &heap, run);
            let l = &gpu.list;
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&pass.root);
            l.SetPipelineState(&pass.pso);
            l.SetComputeRoot32BitConstants(0, WORDS as u32, run.words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
            l.Dispatch(groups[0], groups[1], 1);
            l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
            std::mem::forget(heap);
        }
    }
}

fn kit() -> Option<(Gpu, Passes)> {
    let Some(gpu) = warp() else {
        eprintln!("no WARP adapter: not tested");
        return None;
    };
    let passes = Passes(passes::all(&gpu.device).expect("every pass compiles and is made"));
    Some((gpu, passes))
}

fn words_of(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
}

fn halves_of(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(2).map(|b| half(u16::from_le_bytes(b.try_into().unwrap()))).collect()
}

/// The light a word of the title's holds.
fn unpacked(word: u32) -> [f32; 3] {
    let scale = 2f32.powi((word >> 27) as i32 - 15 - 9);
    [0, 9, 18].map(|at| (word >> at & 511) as f32 * scale)
}

/// A buffer of ours that holds `floats`, from the byte 256 on.
fn floats(gpu: &mut Gpu, floats: &[f32]) -> (ID3D12Resource, u64) {
    let buffer = gpu.buffer(1024, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
    // SAFETY: a mapped buffer of ours, written inside its length.
    unsafe {
        let mut at = std::ptr::null_mut();
        buffer.Map(0, None, Some(&mut at)).unwrap();
        std::ptr::copy_nonoverlapping(floats.as_ptr(), at.cast::<f32>().add(64), floats.len());
        buffer.Unmap(0, None);
    }
    (buffer, 256)
}

/// The title's constants as far as they are read: the size of a layer's view (the others' is another's),
/// the exposures, and what the scene's light is weighed by.
#[derive(Clone, Copy)]
struct Title {
    screen: [f32; 2],
    exposures: [f32; 2],
    falls: [f32; 2],
    taps: f32,
    /// It keeps the light it gathers in 32 bits.
    packed: bool,
}

impl Title {
    fn of(size: [u32; 2]) -> Self {
        Title { screen: size.map(|side| side as f32), exposures: [1.0; 2], falls: [0.0, 1.0], taps: 4.0, packed: true }
    }

    fn numbers(&self, gpu: &mut Gpu, layer: Layer) -> Numbers {
        let mut frame = [900f32; FRAME.1 as usize / 4];
        let screen = layer.screen_at() as usize / 4;
        frame[screen..screen + 2].copy_from_slice(&self.screen);
        [frame[0x190 / 4], frame[0x90 / 4]] = self.falls;
        frame[0x74 / 4] = self.taps;
        frame[0x2A0 / 4] = f32::from_bits(u32::from(self.packed));
        // (So far where the depth is 0, and it looks along its third axis, a right angle wide.)
        let mut camera = [900f32; CAMERA.1 as usize / 4];
        camera[2..].copy_from_slice(&[EYE, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        let [frame, exposures, camera] = [&frame[..], &self.exposures, &camera].map(|numbers| Some(floats(gpu, numbers)));
        Numbers { frame, exposures, camera }
    }
}

/// How far the scene's surface is, where the camera looks.
const EYE: f32 = 3.0;

#[test]
fn a_ray_that_found_nothing_went_the_furthest_and_a_pixel_without_one_none() {
    let Some((mut gpu, passes)) = kit() else { return };
    let size = [9, 1];
    let kept = [0.0, 2.5, -1.0, -10000.0, 10000.0, f32::NAN, 65504.0, 0.125, -2.5];
    let went: Vec<u8> = kept.iter().flat_map(|&v| u32s([v.to_bits(), 1.0f32.to_bits()])).collect();
    let went = gpu.input(size, DXGI_FORMAT_R32G32_FLOAT, 8, &went);
    let reads = [(&went, DXGI_FORMAT_R32G32_FLOAT)];
    let outs = [0, 1].map(|_| output(&mut gpu, size, DXGI_FORMAT_R16_FLOAT, 2, &halves([7.0; 9])));
    let write = |out| [(out, DXGI_FORMAT_R16_FLOAT)];
    let numbers = Title::of(size).numbers(&mut gpu, Layer::Scene);
    passes.run(&mut gpu, Of::SceneRays, size, words(size, Layer::Scene, 1), &reads, Some(&numbers), &write(&outs[0]));
    // A mirror's view, of another size: what is kept is the scene's still.
    let mirror = Title::of([512, 512]).numbers(&mut gpu, Layer::Water);
    passes.run(&mut gpu, Of::WaterRays, size, words(size, Layer::Water, 1), &reads, Some(&mirror), &write(&outs[1]));
    let [scene, other] = gpu.bytes([(&outs[0], UNORDERED), (&outs[1], UNORDERED)], size, 2);
    assert_eq!(halves_of(&scene), [0.0, 2.5, 65504.0, 65504.0, 65504.0, 0.0, 65504.0, 0.125, 2.5]);
    assert_eq!(halves_of(&other), [7.0; 9]);
}

/// Each layer goes by the size of its own view: what the constants have beside it says nothing.
#[test]
fn a_layer_is_known_by_the_size_of_its_own_view() {
    let layers = [Layer::Scene, Layer::Glass, Layer::Water];
    for (layer, of) in layers.into_iter().flat_map(|layer| layers.map(|of| (layer, of))) {
        let Some((mut gpu, passes)) = kit() else { return };
        let size = [4, 1];
        let went = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &f32s([1.0, 2.0, 0.0, -1.0]));
        let out = output(&mut gpu, size, DXGI_FORMAT_R16_FLOAT, 2, &halves([7.0; 4]));
        let numbers = Title::of(size).numbers(&mut gpu, of);
        let reads = [(&went, DXGI_FORMAT_R32_FLOAT)];
        let writes = [(&out, DXGI_FORMAT_R16_FLOAT)];
        passes.run(&mut gpu, Of::SceneRays, size, words(size, layer, 1), &reads, Some(&numbers), &writes);
        let [bytes] = gpu.bytes([(&out, UNORDERED)], size, 2);
        let expected = if layer == of { [1.0, 2.0, 0.0, 65504.0] } else { [7.0; 4] };
        assert_eq!(halves_of(&bytes), expected, "{layer:?} with the constants of {of:?}");
    }
}

#[test]
fn the_water_s_and_the_glass_s_light_is_their_samples_where_a_ray_went() {
    let Some((mut gpu, passes)) = kit() else { return };
    let size = [6, 1];
    let one = [1.0, 1.0, 1.0, 0.0];
    let samples = [one, one, [32768.0, 32768.0, 32768.0, 0.0], [f32::INFINITY, 1.0, 1.0, 0.0], [f32::NAN; 4], [4.0, 4.0, 4.0, 0.0]];
    let samples = gpu.input(size, DXGI_FORMAT_R32G32B32A32_FLOAT, 16, &colours(samples));
    let rays = gpu.input(size, DXGI_FORMAT_R32_UINT, 4, &u32s([0x8000_0000, u32::MAX, 0x8000_0000, 0x8000_0000, 0x8000_0000, 0x4000_0000]));
    let mut kept = || output(&mut gpu, size, DXGI_FORMAT_R32_UINT, 4, &u32s([BEFORE; 6]));
    let outs = [kept(), kept(), kept()];
    let half = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let mut kept = || output(&mut gpu, size, half, 8, &halves([7.0; 24]));
    let plain = [kept(), kept()];
    let reads = [(&samples, DXGI_FORMAT_R32G32B32A32_FLOAT), (&rays, DXGI_FORMAT_R32_UINT)];
    let write = |i: usize| (&outs[i], DXGI_FORMAT_R32_UINT);
    let both = PACKED | PLAIN;
    // The one the title keeps the light in, both being there: packed, then as it is.
    // (Their constants live until the list has run.)
    let kept = [true, false].map(|packed| Title { packed, ..Title::of(size) }.numbers(&mut gpu, Layer::Water));
    for (i, numbers) in kept.iter().enumerate() {
        let writes = [write(i), (&plain[i], half)];
        passes.run(&mut gpu, Of::WaterLight, size, words(size, Layer::Water, both), &reads, Some(numbers), &writes);
    }
    let numbers = Title::of([64, 64]).numbers(&mut gpu, Layer::Glass);
    passes.run(&mut gpu, Of::GlassLight, size, words(size, Layer::Glass, PACKED), &reads, Some(&numbers), &[write(2)]);
    // (Four bytes a texel and eight, in the one run a list has: the wider read has both.)
    let read = [&outs[0], &outs[1], &outs[2], &plain[0], &plain[1]].map(|texture| (texture, UNORDERED));
    let [first, second, other, unwritten, light] = gpu.bytes(read, size, 8);
    let [first, second, other] = [first, second, other].map(|bytes| bytes[..24].to_vec());
    let [unwritten, light] = [unwritten, light].map(|bytes| halves_of(&bytes));
    let first = words_of(&first);
    // A bright sky stays, even one past every number, what is no number goes, and a pixel without a ray has what the title gathered.
    assert_eq!([first[0], first[1], first[5]], [ONE, BEFORE, FOUR]);
    assert_eq!(unpacked(first[2]), [32768.0; 3]);
    assert_eq!([first[3], first[4]].map(unpacked), [[65408.0, 0.0, 0.0], [0.0; 3]]);
    assert_eq!(words_of(&second), [BEFORE; 6], "the title keeps it in the other");
    assert_eq!(unwritten, [7.0; 24], "the title keeps it packed");
    let pixel = |i: usize| <[f32; 4]>::try_from(&light[i * 4..i * 4 + 4]).unwrap();
    assert_eq!([pixel(0), pixel(1), pixel(2), pixel(5)], [one, [7.0; 4], [32768.0, 32768.0, 32768.0, 0.0], [4.0, 4.0, 4.0, 0.0]]);
    assert_eq!([pixel(3), pixel(4)], [[65504.0, 1.0, 1.0, 0.0], [0.0; 4]]);
    assert_eq!(words_of(&other), [BEFORE; 6], "a view of another size");
}

/// A picture of one surface facing the camera, a sample for every pixel.
struct Scene {
    size: [u32; 2],
    light: Vec<[f32; 4]>,
    went: Vec<f32>,
    material: Vec<[u8; 4]>,
}

impl Scene {
    fn flat(size: [u32; 2], light: f32) -> Self {
        let pixels = (size[0] * size[1]) as usize;
        let [r, g, b] = pack_normal([0.0, 0.0, 1.0]);
        Scene { size, light: vec![[light, light, light, 0.0]; pixels], went: vec![3.0; pixels], material: vec![[r, g, b, 51]; pixels] }
    }

    fn at(&self, x: usize, y: usize) -> usize {
        y * self.size[0] as usize + x
    }

    /// What the pass makes of it, by pixel.
    fn weighed(&self, title: Title, exposure: f32) -> Option<Vec<f32>> {
        self.shown(title, exposure, 0)
    }

    /// The same, with the grain of dull surfaces taken out by this many of the averages.
    fn shown(&self, title: Title, exposure: f32, averages: usize) -> Option<Vec<f32>> {
        let (mut gpu, passes) = kit()?;
        let size = self.size;
        let samples = gpu.input(size, DXGI_FORMAT_R32G32B32A32_FLOAT, 16, &colours(self.light.iter().copied()));
        let went = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &f32s(self.went.iter().copied()));
        let material = gpu.input(size, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &self.material.concat());
        let exposure = gpu.input([1, 1], DXGI_FORMAT_R32_FLOAT, 4, &f32s([exposure]));
        let out = output(&mut gpu, size, DXGI_FORMAT_R32_UINT, 4, &u32s(vec![BEFORE; self.light.len()]));
        let half = DXGI_FORMAT_R16G16B16A16_FLOAT;
        let plain = output(&mut gpu, size, half, 8, &halves(vec![7.0; 4 * self.light.len()]));
        let reads = [
            (&samples, DXGI_FORMAT_R32G32B32A32_FLOAT),
            (&went, DXGI_FORMAT_R32_FLOAT),
            (&material, DXGI_FORMAT_R8G8B8A8_UNORM),
            (&exposure, DXGI_FORMAT_R32_FLOAT),
        ];
        let numbers = title.numbers(&mut gpu, Layer::Scene);
        let writes = [(&out, DXGI_FORMAT_R32_UINT), (&plain, half)];
        let words = words(size, Layer::Scene, PACKED | PLAIN);
        if averages == 0 {
            passes.run(&mut gpu, Of::Weighed, size, words, &reads, Some(&numbers), &writes);
        } else {
            let depth = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &f32s(vec![0.0; self.light.len()]));
            let average = output(&mut gpu, size, DXGI_FORMAT_R32_UINT, 4, &u32s(vec![BEFORE; self.light.len()]));
            let weighed = Run {
                of: Of::Weighed,
                size,
                words,
                reads: std::array::from_fn(|i| reads.get(i).map(|r| (r.0, decode::srv(r.1)))),
                bytes: numbers.read(),
                writes: std::array::from_fn(|i| writes.get(i).copied()),
                ours: &[],
                resting: hit::REST,
            };
            let [first, second] = super::averages(&weighed, (&depth, decode::srv(DXGI_FORMAT_R32_FLOAT)), &average, &[]);
            passes.record(&mut gpu, &first);
            if averages == 2 {
                // SAFETY: an open list of ours and a texture of ours.
                unsafe { gpu.list.ResourceBarrier(&[crate::host::transition(&average, UNORDERED, hit::REST)]) };
                passes.record(&mut gpu, &second);
            }
            // (Until the list has run, as the constants: a test's.)
            std::mem::forget((depth, average));
        }
        if !title.packed {
            let [bytes] = gpu.bytes([(&plain, UNORDERED)], size, 8);
            return Some(halves_of(&bytes).into_iter().step_by(4).collect());
        }
        let [bytes] = gpu.bytes([(&out, UNORDERED)], size, 4);
        Some(words_of(&bytes).into_iter().map(|word| unpacked(word)[0]).collect())
    }
}

#[test]
fn even_light_keeps_its_strength_over_the_title_s_two_exposures() {
    let size = [40, 24];
    for packed in [true, false] {
        let title = Title { exposures: [2.0, 3.0], falls: [0.5, 0.25], taps: 8.0, packed, ..Title::of(size) };
        let Some(out) = Scene::flat(size, 1.0).weighed(title, 1.0) else { return };
        assert!(out.iter().all(|&v| (v - 6.0).abs() < 0.05), "packed {packed}: {:?}", &out[..8]);
    }
}

/// A lone ray to a lamp: weighed down by the dark ones around, which keep what they had.
#[test]
fn a_lone_bright_sample_loses_its_edge_and_nothing_else_does() {
    let mut scene = Scene::flat([48, 48], 0.25);
    let lamp = scene.at(20, 20);
    scene.light[lamp] = [64.0, 64.0, 64.0, 0.0];
    let title = Title { falls: [1.0; 2], taps: 8.0, ..Title::of([48, 48]) };
    let Some(out) = scene.weighed(title, 1.0) else { return };
    assert!(out[lamp] < 16.0 && out[lamp] > 0.25, "{}", out[lamp]);
    let far = scene.at(40, 40);
    assert!((out[far] - 0.25).abs() < 0.01, "{}", out[far]);
    // Beside another surface the lamp is none of its neighbours' business.
    let mut apart = Scene::flat([48, 48], 0.25);
    let lamp = apart.at(20, 20);
    apart.light[lamp] = [64.0, 64.0, 64.0, 0.0];
    apart.material[lamp][3] = 255;
    let Some(out) = apart.weighed(title, 1.0) else { return };
    assert!((out[lamp] - 64.0).abs() < 1.0, "{}", out[lamp]);
}

/// One sample past every number and one that is none, each alone in the dark: the first stays bright.
#[test]
fn an_infinite_sample_is_no_black_spot() {
    let mut scene = Scene::flat([48, 48], 0.25);
    let [sun, none] = [scene.at(12, 12), scene.at(36, 36)];
    scene.light[sun] = [f32::INFINITY, f32::INFINITY, f32::INFINITY, 0.0];
    scene.light[none] = [f32::NAN; 4];
    let title = Title { falls: [1.0; 2], taps: 8.0, ..Title::of([48, 48]) };
    let Some(out) = scene.weighed(title, 1.0) else { return };
    assert!(out[sun] > 0.25 && out[sun].is_finite(), "{}", out[sun]);
    assert_eq!(out[none], 0.0);
}

#[test]
fn without_rays_or_numbers_the_samples_go_as_they_are() {
    let title = Title { exposures: [2.0; 2], falls: [1.0; 2], taps: 8.0, ..Title::of([32, 16]) };
    // No ray at all in a group of pixels, and an exposure that is none.
    let mut empty = Scene::flat([32, 16], 1.0);
    empty.went.fill(0.0);
    let Some(out) = empty.weighed(title, 1.0) else { return };
    assert!(out.iter().all(|&v| v == 1.0));
    let Some(out) = Scene::flat([32, 16], 1.0).weighed(title, f32::NAN) else { return };
    assert!(out.iter().all(|&v| v == 1.0));
    // Another view's: what the title gathered stands.
    let mirror = Title { screen: [512.0; 2], ..title };
    let Some(out) = Scene::flat([32, 16], 1.0).weighed(mirror, 1.0) else { return };
    assert!(out.iter().all(|&v| v == unpacked(BEFORE)[0]));
}

const FLOOR: [u32; 2] = [96, 80];

/// A floor as rough as `roughness` that a lamp shines on by some of its rays, no two beside each other alike.
fn grainy(roughness: f32) -> Scene {
    let mut scene = Scene::flat(FLOOR, 0.5);
    for (i, light) in scene.light.iter_mut().enumerate() {
        let mut x = (i as u32 + 1).wrapping_mul(0x9E37_79B9);
        x = (x ^ (x >> 16)).wrapping_mul(0x7FEB_352D);
        x = (x ^ (x >> 15)).wrapping_mul(0x846C_A68B);
        if (x ^ (x >> 16)) % 10 < 3 {
            *light = [8.0, 8.0, 8.0, 0.0];
        }
    }
    scene.rough(roughness)
}

impl Scene {
    fn rough(mut self, roughness: f32) -> Self {
        self.material.iter_mut().for_each(|surface| surface[3] = (roughness * 255.0).round() as u8);
        self
    }
}

/// The title's numbers for [`FLOOR`].
fn of_the_floor() -> Title {
    Title { falls: [0.7, 0.2], taps: 8.0, ..Title::of(FLOOR) }
}

/// The mean of a floor's light and how far its pixels are from that, away from its edges.
fn mean_and_grain(shown: &[f32]) -> [f32; 2] {
    let inside = |i: usize| (12..84).contains(&(i % FLOOR[0] as usize)) && (12..68).contains(&(i / FLOOR[0] as usize));
    let light: Vec<f32> = shown.iter().enumerate().filter(|&(i, _)| inside(i)).map(|(_, &v)| v).collect();
    let mean = light.iter().sum::<f32>() / light.len() as f32;
    [mean, (light.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / light.len() as f32).sqrt()]
}

#[test]
fn a_dull_floor_loses_its_grain_and_keeps_its_light() {
    for packed in [true, false] {
        let title = Title { packed, ..of_the_floor() };
        // (What is a little dull is averaged once: the second leaves it.)
        for (roughness, once_more) in [(0.3, false), (0.6, true)] {
            let shown = [0, 1, 2].map(|averages| grainy(roughness).shown(title, 1.0, averages));
            let [Some(raw), Some(once), Some(twice)] = shown else { return };
            let [[light, grain], [light_once, grain_once], [light_twice, grain_twice]] = [&raw, &once, &twice].map(|s| mean_and_grain(s));
            println!("roughness {roughness}: light {light} {light_once} {light_twice}, grain {grain} {grain_once} {grain_twice}");
            assert!((light_once / light - 1.0).abs() < 0.015 && (light_twice / light - 1.0).abs() < 0.015);
            assert!(grain_once < 0.4 * grain);
            if once_more {
                assert!(grain_twice < 0.65 * grain_once);
            } else {
                assert!(twice == once);
            }
        }
    }
}

/// What reflects sharply, by its surface or because the thing stands on it, and what no ray was sent for.
#[test]
fn what_reflects_sharply_is_as_its_rays_gave_it_to_the_bit() {
    let mirror = grainy(0.05);
    let mut contact = grainy(0.6);
    contact.went.fill(0.0625);
    let mut none = grainy(0.6);
    none.went.fill(0.0);
    for (what, scene) in [("a mirror", mirror), ("a contact", contact), ("no ray", none)] {
        for packed in [true, false] {
            let title = Title { packed, ..of_the_floor() };
            let Some(raw) = scene.weighed(title, 1.0) else { return };
            assert!(scene.shown(title, 1.0, 2).unwrap() == raw, "{what}, packed {packed}");
        }
    }
}

#[test]
fn no_surface_s_light_goes_over_the_edge_to_another() {
    let [r, g, b] = pack_normal([0.6, 0.0, 0.8]);
    for roughness in [0.3, 0.6] {
        let alpha = (roughness * 255.0) as u8;
        let [up_r, up_g, up_b] = pack_normal([0.0, 0.0, 1.0]);
        for other in [[r, g, b, alpha], [up_r, up_g, up_b, alpha + 40]] {
            let mut scene = Scene::flat(FLOOR, 0.5).rough(roughness);
            let left = |i: usize| i % (FLOOR[0] as usize) < 40;
            for i in 0..scene.light.len() {
                if left(i) {
                    scene.light[i] = [8.0, 8.0, 8.0, 0.0];
                } else {
                    scene.material[i] = other;
                }
            }
            let Some(shown) = scene.shown(of_the_floor(), 1.0, 2) else { return };
            for (i, &light) in shown.iter().enumerate() {
                let own = if left(i) { 8.0 } else { 0.5 };
                assert!((light / own - 1.0).abs() < 0.01, "{other:?}, pixel {i}: {light}, not {own}");
            }
        }
    }
}

/// A ray that found nothing spreads the widest; another view's light is left alone.
#[test]
fn the_averages_go_by_how_far_the_rays_went_and_leave_other_views_alone() {
    let grain = |went: f32| {
        let mut scene = grainy(0.25);
        scene.went.fill(went);
        Some(mean_and_grain(&scene.shown(of_the_floor(), 1.0, 2)?)[1])
    };
    let (Some(near), Some(far), Some(sky)) = (grain(1.0), grain(6.0), grain(-10000.0)) else { return };
    assert!(near > far && far > sky, "{near} {far} {sky}");
    let mirror = Title { screen: [512.0; 2], ..of_the_floor() };
    let Some(out) = grainy(0.6).shown(mirror, 1.0, 2) else { return };
    assert!(out.iter().all(|&v| v == unpacked(BEFORE)[0]));
}

#[test]
fn panes_in_front_of_the_scene_are_kept_and_have_their_own_guides() {
    let Some((mut gpu, passes)) = kit() else { return };
    let size = [4, 1];
    let [r, g, b] = pack_normal([0.0, 0.0, 1.0]);
    // Smooth glass; behind the scene; none; in front, its ray found nothing.
    let word = u32::from_le_bytes([r, g, b, 0xE0]);
    let panes: Vec<u8> = [(word, 0.5f32), (word, 0.1), (0, 0.5), (word, 0.5)].iter().flat_map(|&(w, d)| u32s([w, d.to_bits()])).collect();
    let layer = gpu.input(size, DXGI_FORMAT_R32G32_UINT, 8, &panes);
    let depth = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &f32s([0.25; 4]));
    let went = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &f32s([8.0, 8.0, 8.0, -1.0]));
    let kept = output(&mut gpu, size, DXGI_FORMAT_R32_UINT, 4, &u32s([7; 4]));
    let far = output(&mut gpu, size, DXGI_FORMAT_R16_FLOAT, 2, &halves([7.0; 4]));
    let reads = [(&layer, DXGI_FORMAT_R32G32_UINT), (&depth, DXGI_FORMAT_R32_FLOAT), (&went, DXGI_FORMAT_R32_FLOAT)];
    let writes = [(&kept, DXGI_FORMAT_R32_UINT), (&far, DXGI_FORMAT_R16_FLOAT)];
    let numbers = Title::of(size).numbers(&mut gpu, Layer::Glass);
    passes.run(&mut gpu, Of::Panes, size, words(size, Layer::Glass, 1), &reads, Some(&numbers), &writes);
    // SAFETY: an open list of ours and two textures of ours.
    unsafe { gpu.list.ResourceBarrier(&[&kept, &far].map(|t| crate::host::transition(t, UNORDERED, decode::READ))) };

    let guide = |gpu: &mut Gpu, v: [f32; 4]| output(gpu, size, DXGI_FORMAT_R16G16B16A16_FLOAT, 8, &halves([v; 4].concat()));
    let albedo = guide(&mut gpu, [0.5, 0.5, 0.5, 1.0]);
    let normal = guide(&mut gpu, [1.0, 0.0, 0.0, 0.75]);
    let specular = guide(&mut gpu, [0.0, 0.0, 0.0, 1.0]);
    let hit = output(&mut gpu, size, DXGI_FORMAT_R16_FLOAT, 2, &halves([2.0; 4]));
    let moved = output(&mut gpu, size, DXGI_FORMAT_R16G16_FLOAT, 4, &halves([0.5; 8]));
    let vectors = gpu.input(size, DXGI_FORMAT_R16G16_FLOAT, 4, &halves([0.125; 8]));
    // A camera at the pane's face, looking down its axis.
    let same = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let reads = [(&kept, DXGI_FORMAT_R32_UINT), (&far, DXGI_FORMAT_R16_FLOAT), (&vectors, DXGI_FORMAT_R16G16_FLOAT)];
    let light = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let writes = [(&albedo, light), (&normal, light), (&specular, light), (&hit, DXGI_FORMAT_R16_FLOAT), (&moved, DXGI_FORMAT_R16G16_FLOAT)];
    passes.run(&mut gpu, Of::Glass, size, decode::constants(size, &[same, same]), &reads, None, &writes);
    let [a, n, s] = gpu.bytes([(&albedo, UNORDERED), (&normal, UNORDERED), (&specular, UNORDERED)], size, 8).map(|b| halves_of(&b));
    assert!(a[0] < 0.5 && a[12] < 0.5 && a[4..12] == [0.5, 0.5, 0.5, 1.0].repeat(2)[..], "{a:?}");
    assert!((n[2] - 1.0).abs() < 0.01 && n[3] == 0.0 && n[4..12] == [1.0, 0.0, 0.0, 0.75].repeat(2)[..], "{n:?}");
    assert!((0.03..0.1).contains(&s[0]) && s[4..8] == [0.0, 0.0, 0.0, 1.0], "{s:?}");
}

/// How far a pane's ray went, and its motion, are its own too.
#[test]
fn a_pane_s_ray_and_motion_take_the_place_of_what_is_behind() {
    let Some((mut gpu, passes)) = kit() else { return };
    let size = [2, 1];
    let [r, g, b] = pack_normal([0.0, 0.0, 1.0]);
    let kept = gpu.input(size, DXGI_FORMAT_R32_UINT, 4, &u32s([u32::from_le_bytes([r, g, b, 0]), 0]));
    let far = gpu.input(size, DXGI_FORMAT_R16_FLOAT, 2, &halves([65504.0, 3.0]));
    let vectors = gpu.input(size, DXGI_FORMAT_R16G16_FLOAT, 4, &halves([0.125; 4]));
    let light = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let guides = [0; 3].map(|_| output(&mut gpu, size, light, 8, &halves([0.5; 8])));
    let hit = output(&mut gpu, size, DXGI_FORMAT_R16_FLOAT, 2, &halves([2.0; 2]));
    let moved = output(&mut gpu, size, DXGI_FORMAT_R16G16_FLOAT, 4, &halves([0.5; 4]));
    let same = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let reads = [(&kept, DXGI_FORMAT_R32_UINT), (&far, DXGI_FORMAT_R16_FLOAT), (&vectors, DXGI_FORMAT_R16G16_FLOAT)];
    let writes = [
        (&guides[0], light),
        (&guides[1], light),
        (&guides[2], light),
        (&hit, DXGI_FORMAT_R16_FLOAT),
        (&moved, DXGI_FORMAT_R16G16_FLOAT),
    ];
    passes.run(&mut gpu, Of::Glass, size, decode::constants(size, &[same, same]), &reads, None, &writes);
    // (Two bytes a texel and four: the wider read has both.)
    let [moved] = gpu.bytes([(&moved, UNORDERED)], size, 4);
    assert_eq!(halves_of(&moved), [0.125, 0.125, 0.5, 0.5]);
}

/// Off, or with ray reconstruction not running, or while it does not answer: no texture is made, none
/// is held, and nothing of the title's is touched. On, 14 bytes a pixel, given back when it is off.
#[test]
fn the_card_s_memory_is_taken_while_they_are_raw_alone() {
    let kinds = textures::ALL;
    let sizes = [[1920, 1080], [2560, 1440], [3840, 2160]];
    // Every state there is but the one that is raw.
    for bits in 0..32u32 {
        let on = |bit: u32| bits >> bit & 1 != 0;
        let now = Now { asked: on(0), barred: None, cleaned: on(1), made: on(2), settled: on(3) };
        let mut turns = Turns { grid: on(4), live: true };
        turns.frame(&now);
        assert_eq!(turns.live, bits == 31, "{now:?}");
        let mut textures = Textures::new();
        for (which, size) in kinds.into_iter().flat_map(|which| sizes.map(|size| (which, size))) {
            let mut asked = 0;
            let none = textures.take(turns.live, which, size, |_| {
                asked += 1;
                None
            });
            assert!(none.is_none());
            assert_eq!(asked, u32::from(turns.live), "a texture was asked of the card: {now:?}");
        }
        assert_eq!(textures.bytes(), 0);
    }
    // The run's own: nobody asked for them here.
    assert!(!armed() && !live() && kinds.iter().all(|&which| textures::take(which, sizes[2]).is_none()));
    from_the_start();
    frame_begins();
    resetting();
    assert_eq!((textures::bytes(), armed(), live()), (0, false, false));
    assert!(given(1, sizes[0]).is_none());

    let Some(gpu) = warp() else { return };
    let mut textures = Textures::new();
    for (size, bytes) in [([1920, 1080], 29_030_400), ([2560, 1440], 51_609_600), ([3840, 2160], 116_121_600)] {
        for which in kinds {
            let made = textures.take(true, which, size, |kind: Kind| textures::made(&gpu.device, kind)).expect("a texture");
            assert_eq!(made.kind.size, size);
            // (The next frame has the same one.)
            let again = textures.take(true, which, size, |_| panic!("made twice")).unwrap();
            assert!(Arc::ptr_eq(&made, &again) && textures.held(which, size).is_some());
        }
        assert_eq!(textures.bytes(), bytes, "14 bytes a pixel, whatever size there was before");
        // SAFETY: descriptions of live textures.
        let taken: u64 = kinds
            .iter()
            .map(|&which| unsafe { textures.held(which, size).unwrap().of.GetDesc() })
            .map(|d| d.Width * u64::from(d.Height) * if d.Format == DXGI_FORMAT_R32_UINT { 4 } else { 2 })
            .sum();
        assert_eq!(taken, bytes);
    }
    let old = textures.clear();
    assert!(old.iter().flatten().all(|t| Arc::strong_count(t) == 1), "held by nothing else");
    drop(old);
    assert_eq!(textures.bytes(), 0);
}

#[test]
fn the_programs_and_the_layers_are_those_of_the_title() {
    use leonida_shader::emit::raw_reflections::{BUDGET, PROGRAMS};
    assert!(PROGRAMS.contains(&BUDGET));
    for hash in PROGRAMS {
        assert_eq!(sibling_of(&format!("{hash:016x}")), Some(hash));
        assert_eq!(Layer::of(&format!("{hash:016x}")), None);
    }
    assert_eq!(sibling_of("4031c6c05fa7ec48"), None);
    assert_eq!(Layer::of("4031c6c05fa7ec48"), Some(Layer::Scene));
    assert_eq!(Layer::of("441c0b3940ddfa2d"), Some(Layer::Water));
    assert_eq!(Layer::of("1069ceb574bc92ca"), Some(Layer::Glass));
    assert_eq!(Layer::of("71883e40620a567a"), None, "the one behind the title's own upscale");
}

#[test]
fn what_was_recorded_ahead_of_an_upscale_is_its_own_or_the_one_before_s() {
    let mut noted = Noted::NONE;
    assert!(!noted.of(0) && !noted.of(1));
    noted.note(5);
    noted.note(5);
    assert!(noted.of(5) && noted.of(6) && !noted.of(7));
    // The next frame's, recorded before this one's upscale is called for.
    noted.note(6);
    assert!(noted.of(5) && noted.of(6) && noted.of(7) && !noted.of(8));
}

#[test]
fn a_view_of_a_part_of_a_texture_is_none_of_theirs() {
    let whole = [28, D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32, 0x1688, 0, 0, 1, 0, 0, 0, 0];
    assert!(plain_input(&whole));
    for (at, value) in [(1, D3D12_SRV_DIMENSION_TEXTURE2DARRAY.0 as u32), (4, 1), (6, 1)] {
        let mut other = whole;
        other[at] = value;
        assert!(!plain_input(&other), "{at}");
    }
    let whole = [42, D3D12_UAV_DIMENSION_TEXTURE2D.0 as u32, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(plain_output(&whole));
    for (at, value) in [(1, D3D12_UAV_DIMENSION_TEXTURE2DARRAY.0 as u32), (2, 1), (3, 1)] {
        let mut other = whole;
        other[at] = value;
        assert!(!plain_output(&other), "{at}");
    }
}

/// The numbers the passes read are where the title has them: constants for the frame's, and for the exposures the
/// first element of a buffer, which no constant view shows.
#[test]
fn the_title_s_numbers_are_constants_or_the_start_of_a_buffer() {
    let enough = |view: &View, (_, len): (Place, u32)| shown(view).is_some_and(|(at, bytes)| at != 0 && bytes >= u64::from(len));
    let constants = View::Constant(0x1234_5600, 0x400);
    assert!(enough(&constants, FRAME) && enough(&constants, EXPOSURES));
    assert!(!enough(&View::Constant(0x1234_5600, 0x100), FRAME) && !enough(&View::Constant(0, 0x400), FRAME));
    // A buffer of 4096 bytes in memory of the title's, seen as elements of 16 bytes: one, the third.
    let mut resource = [0u32; 14];
    (resource[0], resource[4]) = (1, 4096);
    let mut desc = [0u32; 16];
    (desc[1], desc[4], desc[6], desc[7]) = (D3D12_SRV_DIMENSION_BUFFER.0 as u32, 2, 1, 16);
    (desc[10], desc[11]) = (0x0001_0000, 3);
    let exposures = View::Placed(false, resource, desc);
    assert_eq!(shown(&exposures), Some((0x3_0001_0020, 16)));
    assert!(enough(&exposures, EXPOSURES) && !enough(&exposures, FRAME));
    // A texture is no numbers, nor is what is written.
    resource[0] = 3;
    assert_eq!(shown(&View::Placed(false, resource, desc)), None);
    resource[0] = 1;
    assert_eq!(shown(&View::Placed(true, resource, desc)), None);
}

#[test]
fn light_is_written_where_the_title_keeps_it_and_as_it_does() {
    let made = [DXGI_FORMAT_R32_UINT, DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R32_FLOAT];
    assert_eq!(made.map(kept_packed), [true, true, false, false, false]);
    assert_eq!(made.map(|f| kept_plain(f).is_some()), [false, false, true, true, false]);
    let none = Lights { packed: None, plain: None };
    assert_eq!((none.outputs(), none.writes().iter().flatten().count()), (0, 0));
}

/// Every place the passes look at is one the title's programs have, of that kind: over the player's own copies of
/// the three that gather (`LEONIDA_CORPUS_DIR`), which are only read.
#[test]
#[ignore = "reads the user's carved shaders (LEONIDA_CORPUS_DIR)"]
fn the_places_are_of_the_kinds_the_title_s_programs_have_there() {
    use leonida_shader::dxbc::{Container, FourCC};
    use leonida_shader::native::{ResourceType, RootType, native_programs};
    let Some(dir) = std::env::var_os("LEONIDA_CORPUS_DIR") else {
        eprintln!("SKIP: LEONIDA_CORPUS_DIR is not set");
        return;
    };
    let mut kinds: Vec<(Layer, Vec<(Place, ResourceType, u8)>)> = Vec::new();
    for path in std::fs::read_dir(dir).expect("the corpus folder").flatten().map(|e| e.path()) {
        if !path.to_string_lossy().ends_with(".dxbc") || !path.to_string_lossy().contains("TemporalResolve") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("a carved shader");
        let hash = blake3::hash(&bytes).to_hex();
        let Some(layer) = Layer::of(&hash[..16]) else { continue };
        let container = Container::parse(&bytes).expect("a container");
        let programs = native_programs(container.part(FourCC::DXIL).expect("its part").data).expect("its programs");
        let used = programs[0].used.iter().filter(|u| u.root == RootType::Table);
        kinds.push((layer, used.map(|u| ((usize::from(u.slot), u64::from(u.table_offset_dwords)), u.kind, u.dwords)).collect()));
    }
    assert_eq!(kinds.len(), 3, "the three programs");
    let any = |place, kind, dwords| kinds.iter().any(|(_, used)| used.contains(&(place, kind, dwords)));
    for (layer, used) in &kinds {
        let has = |place, kind, dwords| assert!(used.contains(&(place, kind, dwords)), "{layer:?}: {place:?} is no {kind:?}");
        has(FRAME.0, ResourceType::Cbv, 4);
        // No constants: what a constant view alone was looked for as.
        has(EXPOSURES.0, ResourceType::Srv, 4);
        if *layer == Layer::Scene {
            has(CAMERA.0, ResourceType::Cbv, 4);
        }
        let (read, written): (&[Place], _) = match layer {
            Layer::Scene => (&[SAMPLES, WENT, MATERIAL, EXPOSURE, DEPTH], LIGHT),
            Layer::Water => (&[LAYER_SAMPLES, LAYER_WORDS, LAYER_WENT], LAYER_LIGHT),
            Layer::Glass => (&[LAYER_SAMPLES, LAYER_WORDS, LAYER_WENT, PANES], LAYER_LIGHT),
        };
        read.iter().for_each(|&place| has(place, ResourceType::Srv, 8));
        written.iter().for_each(|&place| has(place, ResourceType::Uav, 8));
    }
    // (The table of the frame's own textures, which every program has.)
    assert!(any(DEPTH, ResourceType::Srv, 8));
}

#[test]
fn a_picture_that_goes_to_and_fro_does_not_fill_the_log() {
    assert!((1..=40).all(has_a_line) && (41..50).all(|n| !has_a_line(n)) && has_a_line(50) && !has_a_line(51));
}
