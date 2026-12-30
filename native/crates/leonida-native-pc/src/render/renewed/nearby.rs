//! The indirect light a point is given whose own of the frame before is gone, and how long leaves keep theirs
//! (`shaders/replace/light_nearby.hlsli` in 34fb51b8a0312e82), on the card: a made-up picture and what the program says of it.
use std::mem::ManuallyDrop;

use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::pipelines::tests::compiled;
use super::super::testgpu::{Gpu, committed};
use super::tiles::texture;

const RGBA: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
const FLOATS: DXGI_FORMAT = DXGI_FORMAT_R32G32_FLOAT;
const FLOAT: DXGI_FORMAT = DXGI_FORMAT_R32_FLOAT;
const WORDS: DXGI_FORMAT = DXGI_FORMAT_R32G32_UINT;
const WORD: DXGI_FORMAT = DXGI_FORMAT_R32_UINT;

/// What the program reads, by register, and what it writes: the last three are found through table 1's list.
const READ: [DXGI_FORMAT; 20] =
    [RGBA, RGBA, RGBA, RGBA, FLOATS, FLOATS, WORD, WORDS, FLOATS, FLOAT, FLOAT, RGBA, RGBA, WORD, WORD, WORDS, WORD, RGBA, WORD, RGBA];
const WRITTEN: [DXGI_FORMAT; 11] = [RGBA, RGBA, FLOAT, FLOATS, WORD, RGBA, RGBA, RGBA, RGBA, WORD, WORD];
const LISTED: [usize; 3] = [22, 23, 26];
const PREV_MIRRORED: usize = 0;
const PREV_LIGHT: usize = 1;
const PREV_THROUGH: usize = 2;
const PREV_NORMAL: usize = 5;
const KIND: usize = 7;
const MOTION: usize = 8;
const DEPTH: usize = 9;
const PREV_DEPTH: usize = 10;
const NORMAL: usize = 11;
const THROUGH: usize = 12;
const PREV_META: usize = 13;
const STEADY: usize = 14;
const FLAGS: usize = 15;
const PREV_HALF: usize = 16;
const MIRRORED: usize = 17;
const HALF: usize = 18;
const LIGHT: usize = 19;
/// Of what is written: the light, and kind and frames.
const SAYS_LIGHT: usize = 8;
const SAYS_META: usize = 4;

const OTHER: u32 = 0;
const LEAVES: u32 = 3;

fn words(format: DXGI_FORMAT) -> usize {
    match format {
        RGBA => 4,
        FLOATS | WORDS => 2,
        _ => 1,
    }
}

/// A point now: how far away, of what kind, how bright, how steady its probe's light is (of 15), and whether it mirrors.
#[derive(Clone, Copy)]
struct Now {
    away: f32,
    kind: u32,
    light: f32,
    steady: u32,
    mirrors: bool,
}

/// And what the frame before says at its place.
#[derive(Clone, Copy)]
struct Before {
    away: f32,
    kind: u32,
    light: f32,
    frames: u32,
    turned: bool,
}

const NOW: Now = Now { away: 10.0, kind: OTHER, light: 9.0, steady: 15, mirrors: false };
const BEFORE: Before = Before { away: 10.0, kind: OTHER, light: 1.0, frames: 7, turned: false };

struct Scene {
    size: [u32; 2],
    /// How far directions may be apart: 0 at the lowest setting of the indirect light, where they are not compared.
    apart: f32,
    read: Vec<Vec<u32>>,
}

impl Scene {
    fn of(size: [u32; 2], now: impl Fn(u32, u32) -> Now, before: impl Fn(u32, u32) -> Before) -> Scene {
        let count = (size[0] * size[1]) as usize;
        let mut s = Scene { size, apart: 1.0, read: READ.iter().map(|&f| vec![0; count * words(f)]).collect() };
        for i in 0..count {
            let (x, y) = (i as u32 % size[0], i as u32 / size[0]);
            let (n, b) = (now(x, y), before(x, y));
            s.put(LIGHT, i, &[n.light; 3].map(f32::to_bits));
            s.put(PREV_LIGHT, i, &[b.light; 3].map(f32::to_bits));
            s.put(DEPTH, i, &[(1.0 - 1.0 / n.away).to_bits()]);
            s.put(PREV_DEPTH, i, &[b.away.to_bits()]);
            s.put(KIND, i, &[0, n.kind]);
            s.put(STEADY, i, &[n.steady]);
            s.put(FLAGS, i, &[0, if n.mirrors { 4 } else { 0 }]);
            s.put(PREV_META, i, &[b.kind << 6 | b.frames]);
            // Towards the camera, two numbers of twelve bits in three of eight; and sixty degrees off that.
            s.put(NORMAL, i, &[0.25f32, 8.25, 128.25].map(|v| (v / 255.0).to_bits()));
            s.put(PREV_NORMAL, i, &[if b.turned { 0.817f32 } else { 0.5 }, 0.5].map(f32::to_bits));
        }
        s
    }

    fn put(&mut self, texture: usize, at: usize, texel: &[u32]) {
        let n = words(READ[texture]);
        self.read[texture][at * n..][..texel.len()].copy_from_slice(texel);
    }

    /// What `code` makes of it, run `times`: each texture it writes, and the milliseconds a run took.
    fn run(&self, gpu: &Gpu, code: &[u8], times: u32) -> (Vec<Vec<u32>>, f32) {
        let buffer = |words: &[u32]| {
            let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, words.len().max(64) as u64 * 4, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            gpu.write_buffer(&b, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
            b
        };
        let bits = |all: &[(usize, f32)], len: usize| {
            let mut w = vec![0u32; len];
            all.iter().for_each(|&(at, v)| w[at] = v.to_bits());
            w
        };
        let [w, h] = self.size.map(|s| s as f32);
        // The settings: its size, that there is a frame before, how far off a depth may be, for how many frames at most, and how directions count.
        let mut main = bits(&[(4, w), (5, h), (6, 1.0 / w), (7, 1.0 / h), (31, 20.0), (35, self.apart), (46, 1.0), (66, 20.0), (122, 1.0), (128, w / 2.0), (129, h / 2.0)], 33 * 4);
        (main[8], main[33], main[34]) = (1, 32, 32);
        let constants = [
            main,
            vec![0; 43 * 4],
            vec![0; 158 * 4],
            // The camera stands still: a place on the screen is where it was.
            bits(&[(104, 1.0), (109, 1.0), (115, 1.0)], 30 * 4),
        ]
        .map(|w| buffer(&w));
        let camera = bits(&[(2, 1.0), (4, 1.0), (8, 1.0), (12, 1.0), (14, 1000.0), (19, 1.0), (20, 1.0)], 24);
        let exposures = bits(&[(0, 1.0), (1, 1.0)], 4);
        let mut list = vec![0u32; 64];
        LISTED.iter().zip(28..).for_each(|(&entry, at)| list[entry] = at);
        let raw = [camera, exposures.clone(), exposures, list].map(|w| buffer(&w));
        let read: Vec<ID3D12Resource> = READ
            .iter()
            .zip(&self.read)
            .map(|(&f, texels)| {
                let t = texture(&gpu.device, f, self.size, D3D12_RESOURCE_FLAG_NONE);
                gpu.copy_rows(&t, &buffer(texels), f, self.size, self.size[0] * words(f) as u32 * 4, true);
                t
            })
            .collect();
        let written: Vec<ID3D12Resource> = WRITTEN.iter().map(|&f| texture(&gpu.device, f, self.size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)).collect();
        let took = launch(gpu, code, &constants, &raw, &read, &written, [self.size[0].div_ceil(8), self.size[1].div_ceil(4)], times);
        let said = WRITTEN.iter().zip(&written).map(|(&f, t)| {
            let bytes = u64::from(self.size[0] * self.size[1]) * words(f) as u64 * 4;
            let b = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE);
            gpu.copy_rows(t, &b, f, self.size, self.size[0] * words(f) as u32 * 4, false);
            gpu.read_buffer(&b, 0, bytes).as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect()
        });
        (said.collect(), took)
    }

    /// The light of a point, and of how many frames it is said to be.
    fn says(&self, said: &[Vec<u32>], [x, y]: [u32; 2]) -> (f32, u32) {
        let i = (y * self.size[0] + x) as usize;
        (f32::from_bits(said[SAYS_LIGHT][i * 4]), said[SAYS_META][i] & 15)
    }
}

/// Binds as the pack does on NVIDIA's cards: constants and raw buffers by their addresses, the pictures in a table.
#[allow(clippy::too_many_arguments, reason = "a test's")]
fn launch(
    gpu: &Gpu,
    code: &[u8],
    constants: &[ID3D12Resource; 4],
    raw: &[ID3D12Resource; 4],
    read: &[ID3D12Resource],
    written: &[ID3D12Resource],
    groups: [u32; 2],
    times: u32,
) -> f32 {
    // SAFETY: plain creations and a list that runs to its end before what it uses goes; the descriptions outlive the calls.
    unsafe {
        let heap: ID3D12DescriptorHeap = gpu
            .device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 32, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 })
            .unwrap();
        let step = gpu.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
        let place = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + i * step };
        read.iter().enumerate().for_each(|(i, t)| gpu.device.CreateShaderResourceView(t, None, place(i)));
        written.iter().enumerate().for_each(|(i, t)| gpu.device.CreateUnorderedAccessView(t, None, None, place(read.len() + i)));

        let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE { RangeType: kind, NumDescriptors: count, BaseShaderRegister: 0, RegisterSpace: 2, OffsetInDescriptorsFromTableStart: at };
        let ranges = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 20, 0), range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 8, 20)];
        let root = |kind, register| D3D12_ROOT_PARAMETER {
            ParameterType: kind,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: register, RegisterSpace: 1 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let mut parameters = vec![D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 8 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }];
        parameters.extend((128..132).map(|r| root(D3D12_ROOT_PARAMETER_TYPE_CBV, r)));
        parameters.extend([128, 129, 130, 252].map(|r| root(D3D12_ROOT_PARAMETER_TYPE_SRV, r)));
        parameters.push(D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 2, pDescriptorRanges: ranges.as_ptr() } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        });
        let samplers = [(0, D3D12_FILTER_MIN_MAG_MIP_POINT), (1, D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT)].map(|(register, filter)| D3D12_STATIC_SAMPLER_DESC {
            Filter: filter,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxLOD: D3D12_FLOAT32_MAX,
            ShaderRegister: register,
            ..Default::default()
        });
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: parameters.len() as u32,
            pParameters: parameters.as_ptr(),
            NumStaticSamplers: 2,
            pStaticSamplers: samplers.as_ptr(),
            Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED,
        };
        let mut blob = None;
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None).unwrap();
        let blob = blob.unwrap();
        let signature: ID3D12RootSignature =
            gpu.device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())).unwrap();
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(signature.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pipeline: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).unwrap();
        ManuallyDrop::drop(&mut desc.pRootSignature);
        let began = std::time::Instant::now();
        gpu.run(|l| {
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&signature);
            l.SetPipelineState(&pipeline);
            l.SetComputeRoot32BitConstants(0, 8, [0u32; 8].as_ptr().cast(), 0);
            constants.iter().zip(1..).for_each(|(b, i)| l.SetComputeRootConstantBufferView(i, b.GetGPUVirtualAddress()));
            raw.iter().zip(5..).for_each(|(b, i)| l.SetComputeRootShaderResourceView(i, b.GetGPUVirtualAddress()));
            l.SetComputeRootDescriptorTable(9, heap.GetGPUDescriptorHandleForHeapStart());
            for _ in 0..times {
                l.Dispatch(groups[0], groups[1], 1);
                l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
            }
        });
        began.elapsed().as_secs_f32() * 1000.0 / times as f32
    }
}

/// The program with its views at registers, compiled here.
fn ours() -> Option<Vec<u8>> {
    let shared = include_str!("../../../../../pack/shaders/replace/view_heap_layout.hlsli");
    let nearby = include_str!("../../../../../pack/shaders/replace/light_nearby.hlsli");
    let program = include_str!("../../../../../pack/shaders/replace/34fb51b8a0312e82.compute.hlsl");
    let program = program.replace("#include \"view_heap_layout.hlsli\"", shared).replace("#include \"light_nearby.hlsli\"", nearby);
    compiled("cs_6_6", &format!("#define LEONIDA_NATIVE_PACK_TABLES\n{program}"))
}

const SIZE: [u32; 2] = [64, 32];

#[track_caller]
fn about((light, frames): (f32, u32), want: f32, of: u32, what: &str) {
    assert!((light - want).abs() < 0.002 * want.max(1.0) && frames == of, "{what}: {light} of {frames} frames, not {want} of {of}");
}

/// What is brighter than one is mixed by its root: 9 now and 1 before, the now a share of `n`.
fn mixed(n: f32) -> f32 {
    (3.0 + (1.0 - 3.0) * (1.0 - 1.0 / n)).powi(2)
}

#[test]
fn a_light_that_fits_is_kept_as_the_title_keeps_it_and_longer_on_leaves() {
    let (Some(gpu), Some(code)) = (Gpu::get(), ours()) else { return };
    let cases = [
        (OTHER, 15, 8, "steady"),
        (OTHER, 3, 3, "less so"),
        (OTHER, 0, 1, "not at all"),
        (1, 3, 3, "a person"),
        (LEAVES, 15, 8, "steady light on leaves"),
        (LEAVES, 3, 8, "less so there"),
        (LEAVES, 0, 8, "not at all there"),
    ];
    for (kind, steady, frames, what) in cases {
        let s = Scene::of(SIZE, |_, _| Now { kind, steady, ..NOW }, |_, _| Before { kind, ..BEFORE });
        about(s.says(&s.run(&gpu, &code, 1).0, [20, 10]), mixed(frames as f32), frames, what);
    }
}

/// At the lowest setting no direction is compared, and the light is kept all the same. (By the title's own program every frame starts anew there.)
#[test]
fn a_light_is_kept_where_no_direction_is_compared() {
    let (Some(gpu), Some(code)) = (Gpu::get(), ours()) else { return };
    for (kind, steady, frames) in [(OTHER, 15, 8), (OTHER, 3, 3), (OTHER, 0, 1), (1, 15, 8), (LEAVES, 15, 8)] {
        for turned in [false, true] {
            let mut s = Scene::of(SIZE, |_, _| Now { kind, steady, ..NOW }, |_, _| Before { kind, turned, ..BEFORE });
            s.apart = 0.0;
            about(s.says(&s.run(&gpu, &code, 1).0, [20, 10]), mixed(frames as f32), frames, "not compared");
        }
    }
    // What stood elsewhere has no part in it.
    let mut s = Scene::of(SIZE, |_, _| NOW, |_, _| Before { away: 20.0, ..BEFORE });
    s.apart = 0.0;
    about(s.says(&s.run(&gpu, &code, 1).0, [20, 10]), 9.0, 1, "another depth");
}

#[test]
fn a_point_whose_own_light_is_gone_takes_it_from_nearby() {
    let (Some(gpu), Some(code)) = (Gpu::get(), ours()) else { return };
    {
        let kind = LEAVES;
        let strip = |x: u32, b: Before| if x / 2 == 10 { Before { away: 20.0, light: 50.0, ..b } } else { b };
        let s = Scene::of(SIZE, |_, y| Now { kind, mirrors: y > 20, ..NOW }, |x, _| strip(x, Before { kind, ..BEFORE }));
        let said = s.run(&gpu, &code, 1).0;
        for x in 19..23 {
            about(s.says(&said, [x, 10]), mixed(8.0), 8, "beside what was in front");
        }
        // (The frames of a mirroring point's reflections go by the same number, and those have none from nearby.)
        about(s.says(&said, [20, 25]), mixed(8.0), 4, "a mirroring one");
        about(s.says(&said, [10, 25]), mixed(8.0), 8, "a mirroring one that has its own");
    }
    // One that has turned: the light of a leaf's other side will do.
    for (kind, want, frames) in [(OTHER, 9.0, 1), (LEAVES, mixed(8.0), 8)] {
        let s = Scene::of(SIZE, |_, _| Now { kind, ..NOW }, |_, _| Before { kind, turned: true, ..BEFORE });
        about(s.says(&s.run(&gpu, &code, 1).0, [20, 10]), want, frames, "turned");
    }
}

/// Something stood before the ground a frame ago, sixteen points wide, and the ground beside it was dark: its edge as it was is not to be seen.
#[test]
fn what_drives_on_leaves_no_ring_on_the_ground() {
    let (Some(gpu), Some(code)) = (Gpu::get(), ours()) else { return };
    for kind in [OTHER, 1, 2] {
        let was = |x: u32| if (20..36).contains(&x) { Before { away: 5.0, light: 50.0, kind, ..BEFORE } } else { Before { kind, ..BEFORE } };
        let s = Scene::of(SIZE, |_, _| Now { kind, ..NOW }, |x, _| was(x));
        let said = s.run(&gpu, &code, 1).0;
        for x in 20..36 {
            about(s.says(&said, [x, 10]), 9.0, 1, "where it stood");
        }
        about(s.says(&said, [10, 10]), mixed(8.0), 8, "beside it");
    }
}

#[test]
fn where_none_is_near_this_frames_light_is_evened_out() {
    let (Some(gpu), Some(code)) = (Gpu::get(), ours()) else { return };
    // Stripes of 0 and 16 two points wide, and further down something far behind that is very bright.
    let now = |x: u32, y: u32| Now { away: if y < 16 { 10.0 } else { 30.0 }, light: if y >= 16 { 400.0 } else { (x / 2 % 2 * 16) as f32 }, kind: LEAVES, ..NOW };
    let s = Scene::of(SIZE, now, |_, _| Before { away: 100.0, ..BEFORE });
    let said = s.run(&gpu, &code, 1).0;
    about(s.says(&said, [20, 8]), (6.0f32 * 4.0 / 9.0).powi(2), 1, "a dark one");
    about(s.says(&said, [22, 8]), (3.0f32 * 4.0 / 9.0).powi(2), 1, "a bright one");
    about(s.says(&said, [20, 15]), (4.0f32 * 4.0 / 6.0).powi(2), 1, "at an edge, without what is behind");
    // What is of another kind does not count either.
    let s = Scene::of(SIZE, |x, y| Now { kind: (x / 2 + 1) % 2 * LEAVES, ..now(x, y) }, |_, _| Before { away: 100.0, ..BEFORE });
    let said = s.run(&gpu, &code, 1).0;
    about(s.says(&said, [20, 8]), 0.0, 1, "leaves");
    about(s.says(&said, [22, 8]), 16.0, 1, "what is among them");
}

/// Where there are no leaves, all the program writes is what the title's own does, also behind what moved away and at the edges; and what both take
/// of the card.
#[test]
#[ignore = "needs the pack (a player's own)"]
fn all_else_is_as_the_titles_own_program_has_it() {
    use super::super::desc::Stage;
    use super::super::pack::{Pack, tests::real};
    let (Some(gpu), Some(code)) = (Gpu::get(), ours()) else { return };
    let pack = Pack::open(&real()).unwrap();
    let theirs = pack.program(0x34fb_51b8_a031_2e82, Stage::Compute).unwrap();
    let mut seed = 0x1234_5678u32;
    let mut any = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let mut unit = move || (any() >> 8) as f32 / 16_777_216.0;
    let size = [256u32, 128];
    let mut s = Scene::of(size, |x, y| Now { kind: (x / 32 + y / 32) % 3, ..NOW }, |x, y| Before { kind: (x / 32 + y / 32) % 3, ..BEFORE });
    for i in 0..(size[0] * size[1]) as usize {
        let [light, before, mirrored, was, through, once] = [0; 6].map(|_| [0; 3].map(|_| (unit() * 6.0).to_bits()));
        s.put(LIGHT, i, &light);
        s.put(PREV_LIGHT, i, &before);
        s.put(MIRRORED, i, &mirrored);
        s.put(PREV_MIRRORED, i, &was);
        s.put(THROUGH, i, &through);
        s.put(PREV_THROUGH, i, &once);
        s.put(MOTION, i, &[0; 2].map(|_| ((unit() - 0.5) * 0.02).to_bits()));
        let sign = if unit() < 0.5 { -1.0 } else { 1.0 };
        // (Something stood before a part of it.)
        let front = (100..140).contains(&(i as u32 % size[0]));
        s.put(PREV_DEPTH, i, &[(sign * (if front { 5.0 } else { 10.0 } + unit() * 0.2)).to_bits()]);
        s.put(STEADY, i, &[(unit() * 128.0) as u32]);
        s.put(FLAGS, i, &[0, (unit() * 16.0) as u32]);
        let [kind, frames] = [s.read[KIND][i * 2 + 1], (unit() * 15.0) as u32 + 1];
        s.put(PREV_META, i, &[kind << 6 | frames | ((unit() * 4.0) as u32) << 4]);
        s.put(PREV_HALF, i, &[(unit() * 65536.0) as u32]);
        s.put(HALF, i, &[(unit() * 65536.0) as u32]);
    }
    let [a, b] = [&*theirs.code, &*code].map(|c| s.run(&gpu, c, 1).0);
    for (n, &f) in WRITTEN.iter().enumerate() {
        let (mut off, mut all) = (0, 0);
        for i in 0..(size[0] * size[1]) as usize {
            let k = words(f);
            let [a, b] = [&a, &b].map(|s| &s[n][i * k..][..k]);
            all += 1;
            off += u32::from(match f {
                WORD | WORDS => a != b,
                _ => a.iter().zip(b).any(|(a, b)| (f32::from_bits(*a) - f32::from_bits(*b)).abs() > 0.002 * f32::from_bits(*a).abs().max(0.05)),
            });
        }
        println!("written {n}: {off} of {all} points differ");
        assert!(off * 200 < all, "written {n}: {off} of {all}");
    }
    // The time at 2560x1440: all fits, a fifth of the picture is leaves without a light of their own, and none has one.
    for (share, what) in [(0, "all fits"), (5, "a fifth has none, and finds some"), (1, "there is none")] {
        let gone = |x: u32, y: u32| share == 1 || share == 5 && (x / 3 * 7 + y / 3 * 13) % 5 == 0;
        let s = Scene::of([2560, 1440], |_, _| Now { kind: LEAVES, ..NOW }, |x, y| Before { kind: LEAVES, away: if gone(x, y) { 30.0 } else { 10.0 }, ..BEFORE });
        s.run(&gpu, &code, 400);
        let [a, b] = [&*theirs.code, &*code].map(|c| s.run(&gpu, c, 400).1);
        println!("{what}: {a:.3} ms before, {b:.3} ms now");
    }
}
