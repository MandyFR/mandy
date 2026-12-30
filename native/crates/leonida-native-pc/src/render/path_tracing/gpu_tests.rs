use super::super::config::{Params, Plain};
use super::*;
use crate::render::testgpu::{Gpu, committed};
use windows::core::Interface;

fn build(gpu: &Gpu, inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS) -> ID3D12Resource {
    let device: ID3D12Device5 = gpu.device.cast().unwrap();
    let mut sizes = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        device.GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut sizes);
    }
    let mut out: Option<ID3D12Resource> = None;
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = space::buffer_desc(sizes.ResultDataMaxSizeInBytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE, None, &mut out) }.unwrap();
    let out = out.unwrap();
    let scratch = written_buffer(&device, sizes.ScratchDataSizeInBytes.max(256)).unwrap();
    gpu.run(|list| unsafe {
        list.BuildRaytracingAccelerationStructure(
            &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: out.GetGPUVirtualAddress(),
                Inputs: inputs,
                ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
                ..Default::default()
            },
            None,
        );
    });
    out
}

// A flat receiver at z=1.96 sees this occluder on some of its two
// contact rays. The same surface sends on a bright probe's light with the bounce.
const WALL: [[f32; 3]; 3] = [[-10., -10., 1.4], [10., -10., 1.4], [0., 10., 1.4]];
// Its edge crosses the receiver: every pixel sees both the open side and
// the lit side, and those under the edge see part of the sun.
const EDGE: [[f32; 3]; 3] = [[0., -20., 1.4], [40., 0., 1.4], [0., 20., 1.4]];

fn occluder(gpu: &Gpu, vertices: [[f32; 3]; 3]) -> [ID3D12Resource; 2] {
    let data = Mapped::new(&gpu.device, 256).unwrap();
    unsafe { (data.cpu as *mut [[f32; 3]; 3]).write(vertices) };
    let geometry = D3D12_RAYTRACING_GEOMETRY_DESC {
        Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
        Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
        Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
            Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                VertexCount: 3,
                VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                    StartAddress: data.va,
                    StrideInBytes: 12,
                },
                ..Default::default()
            },
        },
    };
    let blas = build(
        gpu,
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
            NumDescs: 1,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                pGeometryDescs: &geometry,
            },
            ..Default::default()
        },
    );
    // build() waits for completion, so the upload can now hold the instance.
    unsafe {
        (data.cpu as *mut D3D12_RAYTRACING_INSTANCE_DESC).write(D3D12_RAYTRACING_INSTANCE_DESC {
            Transform: [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.],
            _bitfield1: 0xff00_0000,
            _bitfield2: (D3D12_RAYTRACING_INSTANCE_FLAG_TRIANGLE_CULL_DISABLE.0 as u32) << 24,
            AccelerationStructure: blas.GetGPUVirtualAddress(),
        });
    }
    let tlas = build(
        gpu,
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
            Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
            NumDescs: 1,
            Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: data.va },
            ..Default::default()
        },
    );
    [tlas, blas]
}

fn bright_probe(device: &ID3D12Device, cpu: impl Fn(u32) -> D3D12_CPU_DESCRIPTOR_HANDLE) -> Mapped {
    // One cascade, one probe, constant SH, cache-to-stock exposure of 128.
    let data = Mapped::new(device, 2304).unwrap();
    let words = unsafe { std::slice::from_raw_parts_mut(data.cpu as *mut u32, 2304 / 4) };
    words.fill(0);
    words[1420 / 4..1428 / 4].fill(1);
    words[1436 / 4] = 5f32.to_bits();
    words[1840 / 4] = 1;
    words[2048 / 4] = 0x4c00_4c00; // half(16) in RGB
    words[2048 / 4 + 1] = 0x4c00;
    words[2176 / 4 + 1] = 128f32.to_bits();
    words[2176 / 4 + 2] = 1f32.to_bits();
    for (i, offset, bytes) in [(0, 0, 1844), (1, 1920, 4), (2, 2048, 56), (5, 2176, 12)] {
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: if i == 1 {
                DXGI_FORMAT_R32_UINT
            } else {
                DXGI_FORMAT_R32_TYPELESS
            },
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    FirstElement: offset / 4,
                    NumElements: bytes / 4,
                    Flags: if i == 1 {
                        D3D12_BUFFER_SRV_FLAG_NONE
                    } else {
                        D3D12_BUFFER_SRV_FLAG_RAW
                    },
                    ..Default::default()
                },
            },
        };
        unsafe { device.CreateShaderResourceView(&data.resource, Some(&desc), cpu(8 + i)) };
    }
    data
}

/// How much the picture boils: the deviation over time of the mean of each
/// 4x4 block, which is the noise Ray Reconstruction cannot tell from light.
fn boil(frames: &[Vec<f32>]) -> f32 {
    let blocks = |frame: &Vec<f32>| -> Vec<f32> {
        (0..64)
            .map(|b| {
                let (x, y) = (4 * (b % 8), 4 * (b / 8));
                (0..16).map(|i| frame[(y + i / 4) * 32 + x + i % 4]).sum::<f32>() / 16.
            })
            .collect()
    };
    let all: Vec<_> = frames.iter().map(blocks).collect();
    let n = all.len() as f32;
    let variance = |b: usize| {
        let mean = all.iter().map(|f| f[b]).sum::<f32>() / n;
        all.iter().map(|f| (f[b] - mean).powi(2)).sum::<f32>() / (n - 1.)
    };
    ((0..64).map(variance).sum::<f32>() / 64.).sqrt()
}

/// How far pixels stay from the others along the edge, which see the same,
/// when all frames are taken together.
fn pattern(frames: &[Vec<f32>]) -> f32 {
    let at = |i: usize| frames.iter().map(|f| f[i]).sum::<f32>() / frames.len() as f32;
    let column = |x: usize| {
        let all: Vec<_> = (0..32).map(|y| at(y * 32 + x)).collect();
        let mean = all.iter().sum::<f32>() / 32.;
        all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / 32.
    };
    ((0..32).map(column).sum::<f32>() / 32.).sqrt()
}

/// A positive, normal half.
fn half(bits: u16) -> f32 {
    f32::from_bits((u32::from(bits) << 13) + (112 << 23))
}

fn mean(frames: &[Vec<f32>]) -> f32 {
    frames.iter().flatten().sum::<f32>() / (frames.len() * 32 * 32) as f32
}

const SIZE: [u32; 2] = [32, 32];
const BOIL: std::ops::Range<u32> = 100..116;

/// All that a run needs, without the engine.
struct Bench {
    gpu: Gpu,
    heap: ID3D12DescriptorHeap,
    step: u32,
}

impl Bench {
    fn new() -> Option<Bench> {
        let Some(gpu) = Gpu::get() else {
            println!("SKIP: no card");
            return None;
        };
        if crate::render::card::rays_of(&gpu.device) < D3D12_RAYTRACING_TIER_1_1.0 {
            println!("SKIP: this card traces no rays out of ordinary programs");
            return None;
        }
        let ty = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: ty, NumDescriptors: 32, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 };
        let heap = unsafe { gpu.device.CreateDescriptorHeap(&desc) }.unwrap();
        let step = unsafe { gpu.device.GetDescriptorHandleIncrementSize(ty) };
        Some(Bench { gpu, heap, step })
    }

    fn cpu(&self, n: u32) -> Place {
        Place { ptr: unsafe { self.heap.GetCPUDescriptorHandleForHeapStart() }.ptr + (n * self.step) as usize }
    }

    fn card(&self, n: u32) -> Handle {
        Handle { ptr: unsafe { self.heap.GetGPUDescriptorHandleForHeapStart() }.ptr + u64::from(n * self.step) }
    }

    /// A texture of one value.
    fn plain(&self, format: DXGI_FORMAT, texel: &[u8]) -> ID3D12Resource {
        let texture = passes::texture(&self.gpu.device, SIZE, format).unwrap();
        let upload = Mapped::new(&self.gpu.device, 32 * 256).unwrap();
        for (x, y) in (0..32).flat_map(|y| (0..32).map(move |x| (x, y))) {
            unsafe { std::ptr::copy_nonoverlapping(texel.as_ptr(), (upload.cpu as *mut u8).add(y * 256 + x * texel.len()), texel.len()) };
        }
        self.gpu.copy_rows(&texture, &upload.resource, format, SIZE, 256, true);
        texture
    }

    /// Runs a program on `reads`: the picture's rows, and what it counted last.
    fn run(&self, frame: &Frame<'_>, given: &Given, scene: &Scene, reads: [Seen<'_>; 3], more: Option<&ID3D12Resource>, texel: usize) -> (Vec<u8>, u32) {
        let device = &self.gpu.device;
        let format = frame.lane.format();
        let out = passes::texture(device, SIZE, format).unwrap();
        let mut flight = Flight::new(device, frame.lane, SIZE).unwrap();
        let target = flight.target(device, &reads, &out).unwrap();
        assert!(target == out && flight.scratch.is_none());
        write_views(device, reads, (&target, format), |n| self.cpu(n));
        let pass = pass(device, given.program).unwrap();
        let given = Given { sun: given.sun.map(|va| if va == 0 { flight.constants.va } else { va }), ..*given };
        self.gpu.run(|list| {
            unsafe { list.SetDescriptorHeaps(&[Some(self.heap.clone())]) };
            let read = || reads.iter().map(|(t, _)| *t).chain(more);
            read().for_each(|t| turn(list, t, Is::Home, Is::Read));
            turn(list, &target, Is::Home, Is::Written);
            run(list, &pass, &flight, &given, scene, [0, 1, 2, 3].map(|n| self.card(n)));
            read().for_each(|t| turn(list, t, Is::Read, Is::Home));
            turn(list, &target, Is::Written, Is::Home);
        });
        let read = committed(device, D3D12_HEAP_TYPE_READBACK, 8192, D3D12_RESOURCE_FLAG_NONE);
        self.gpu.copy_rows(&out, &read, format, SIZE, 256, false);
        let mut at = std::ptr::null_mut();
        let rows = unsafe {
            read.Map(0, None, Some(&mut at)).unwrap();
            let rows = std::slice::from_raw_parts(at.cast::<u8>(), 8192).chunks_exact(256).flat_map(|row| row[..32 * texel].to_vec()).collect();
            read.Unmap(0, Some(&D3D12_RANGE::default()));
            rows
        };
        let counted = self.gpu.read_buffer(&flight.counted, 60, 4);
        assert_eq!(self.gpu.complaints(), Vec::<String>::new());
        (rows, u32::from_le_bytes(counted.try_into().unwrap()))
    }
}

/// The camera looks along z at a wall two metres away.
fn frame<'a>(lane: Lane, params: &'a Params, index: u32, zoom: f32) -> Frame<'a> {
    Frame {
        lane,
        lens: camera::Lens { rays: [[zoom, 0., 0.], [0., zoom, 0.], [0., 0., 1.]], depth: [1., 1., 0.01], inv_size: [1. / 32.; 2], jitter: [0.; 2], depth_inverted: true },
        size: SIZE,
        to_sun: [0., 0., 1.],
        sun_color: [0.; 3],
        bound: camera::FAR_BOUND | camera::STOCK_HITS | if lane == Lane::Indirect { camera::STEADY_SAMPLES } else { 0 },
        index,
        params,
        near_radius: 250.,
        traced: true,
    }
}

fn top(gpu: &Gpu) -> ID3D12Resource {
    let inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
        ..Default::default()
    };
    build(gpu, inputs)
}

fn va(of: &ID3D12Resource) -> u64 {
    unsafe { of.GetGPUVirtualAddress() }
}

const WHITE: [u8; 8] = [0, 60, 0, 60, 0, 60, 0, 60];
/// 1/64 in each colour.
const DARK: [u8; 8] = [0, 36, 0, 36, 0, 36, 0, 60];
const PROGRAMS_OF: [Program; 4] = [Program::Sun, Program::Contact, Program::Guide, Program::Bounce];

#[test]
fn rays_find_what_stands_there_and_nothing_else() {
    let Some(b) = Bench::new() else { return };
    let device = &b.gpu.device;
    let empty = top(&b.gpu);
    let corners = written_buffer(device, 4096).unwrap();
    let scene = Scene { roots: [va(&empty); 2], corners: [va(&corners); 3], flags: 0 };
    let bounce = std::array::from_fn(|i| {
        no_view(device, i, b.cpu(i as u32 + 8));
        b.card(i as u32 + 8)
    });
    let depth = b.plain(DXGI_FORMAT_R32_FLOAT, &0.5f32.to_le_bytes());
    let normal = b.plain(DXGI_FORMAT_R8G8B8A8_UNORM, &[128, 128, 128, 255]);
    let facing = b.plain(DXGI_FORMAT_R8G8B8A8_UNORM, &[128, 255, 255, 255]);
    let given = |frame: &Frame<'_>, program| Given { program, words: frame.words(), sun: [0; SUN_BUFFERS], bounce };

    // Nothing stands anywhere: every picture is as the engine has it.
    for program in PROGRAMS_OF {
        let (lane, texel): (_, &[u8]) = match program {
            Program::Sun => (Lane::Sun, &[255]),
            Program::Guide => (Lane::Guide, &[0, 60]),
            _ => (Lane::Indirect, &WHITE),
        };
        let params = Params::default();
        let f = frame(lane, &params, 77, 1.0);
        let stock = b.plain(lane.format(), texel);
        let reads = [(&depth, DXGI_FORMAT_R32_FLOAT), (&normal, DXGI_FORMAT_R8G8B8A8_UNORM), (&stock, lane.format())];
        let (rows, counted) = b.run(&f, &given(&f, program), &scene, reads, None, texel.len());
        assert!(rows.chunks_exact(texel.len()).all(|t| t == texel), "{program:?}");
        assert!(lane != Lane::Indirect || counted == 77, "{program:?} ran");
    }

    let wall = occluder(&b.gpu, WALL);
    let edge = occluder(&b.gpu, EDGE);
    let atlas = b.plain(DXGI_FORMAT_R32_FLOAT, &100f32.to_le_bytes());
    let red = |rows: &[u8]| rows.chunks_exact(8).map(|t| u16::from_le_bytes([t[0], t[1]])).collect::<Vec<_>>();
    let white = b.plain(Lane::Indirect.format(), &WHITE);
    let reads = |stock| [(&depth, DXGI_FORMAT_R32_FLOAT), (&facing, DXGI_FORMAT_R8G8B8A8_UNORM), (stock, Lane::Indirect.format())];

    // Something close takes a part of the light, and evenly from picture to picture.
    let behind = Scene { roots: [va(&wall[0]), va(&empty)], ..scene };
    let mut before: Option<Vec<u16>> = None;
    for index in [79, 80] {
        let params = Params::default();
        let f = frame(Lane::Indirect, &params, index, 1.0);
        let now = red(&b.run(&f, &given(&f, Program::Contact), &behind, reads(&white), None, 8).0);
        // (Between a half and one two halves that follow each other are 1/2048 apart.)
        assert!(now.iter().all(|v| (0x3800..=0x3c00).contains(v)) && now.iter().any(|&v| v < 0x3b00));
        if let Some(before) = &before {
            let apart = now.iter().zip(before).map(|(a, &b)| f32::from(a.abs_diff(b)) / 2048.).sum::<f32>() / 1024.;
            assert!(apart < 0.085, "it flickers: {apart}");
        }
        before = Some(now);
    }
    // To bring the engine's light into our format it is left as it is.
    let params = Params { indirect_plain: Plain::One, ..Params::default() };
    let f = frame(Lane::Indirect, &params, 81, 1.0);
    assert_eq!(b.run(&f, &given(&f, Program::Contact), &behind, reads(&white), None, 8).0, WHITE.repeat(1024));

    // A bright probe lights what stands there, and that lights the wall, within bounds.
    read_view(device, (&atlas, DXGI_FORMAT_R32_FLOAT), b.cpu(11));
    let _probe = bright_probe(device, |n| b.cpu(n));
    let dark = b.plain(Lane::Indirect.format(), &DARK);
    let params = Params::of(super::super::Mode::Full);
    let bounced = |index, roots| {
        let mut f = frame(Lane::Indirect, &params, index, 1.0);
        f.bound |= camera::PROBES_BOUND;
        red(&b.run(&f, &given(&f, Program::Bounce), &Scene { roots, ..scene }, reads(&dark), Some(&atlas), 8).0)
    };
    let now = bounced(81, behind.roots);
    assert!(now.iter().any(|&v| v > 0x2400) && now.iter().all(|&v| v <= 0x3100));

    // Over time neither boils, and no pattern stays.
    let half_open = [va(&edge[0]), va(&empty)];
    let lit: Vec<_> = BOIL.map(|i| bounced(i, half_open).into_iter().map(half).collect()).collect();
    let sun = Params { sun_radius_deg: 3., ..Params::default() };
    let open = b.plain(Lane::Sun.format(), &[255]);
    let shaded: Vec<_> = BOIL
        .map(|i| {
            // A narrow view of a wide sun: its half shadow fills most of it.
            let f = Frame { to_sun: [0., 0., -1.], ..frame(Lane::Sun, &sun, i, 0.02) };
            let reads = [(&depth, DXGI_FORMAT_R32_FLOAT), (&facing, DXGI_FORMAT_R8G8B8A8_UNORM), (&open, Lane::Sun.format())];
            let rows = b.run(&f, &given(&f, Program::Sun), &Scene { roots: half_open, ..scene }, reads, None, 1).0;
            // (The engine keeps the root of what arrives.)
            rows.into_iter().map(|v| (f32::from(v) / 255.).powi(2)).collect::<Vec<_>>()
        })
        .collect();
    for (name, frames, light, boils, stays) in [("sun", &shaded, 0.5, 0.036, 0.035), ("bounce", &lit, 0.065, 0.003, 0.0032)] {
        let (is, boil, pattern) = (mean(frames), boil(frames), pattern(frames));
        println!("{name}: light {is}, boils {boil}, pattern {pattern}");
        assert!((is - light).abs() < 0.02 * light && boil < boils && pattern < stays, "{name}");
    }
}

/// The clouds' shadow lies over the sun's by their own numbers, with the camera in the middle; where they are wanted and cannot be read, the picture
/// stays the engine's.
#[test]
fn clouds_dim_the_sun() {
    let Some(b) = Bench::new() else { return };
    let device = &b.gpu.device;
    let empty = top(&b.gpu);
    let scene = Scene { roots: [va(&empty); 2], corners: [0; 3], flags: 0 };
    let depth = b.plain(DXGI_FORMAT_R32_FLOAT, &0.5f32.to_le_bytes());
    let facing = b.plain(DXGI_FORMAT_R8G8B8A8_UNORM, &[128, 255, 255, 255]);
    // (0, 1, 10, 0)
    let picture = b.plain(DXGI_FORMAT_R16G16B16A16_FLOAT, &[0x00, 0x00, 0x00, 0x3c, 0x00, 0x49, 0x00, 0x00]);
    const PICTURE: u32 = 20;
    read_view(device, (&picture, DXGI_FORMAT_R16G16B16A16_FLOAT), b.cpu(PICTURE));
    let [numbers, over] = [0, 1].map(|_| Mapped::new(device, 1024).unwrap());
    let params = Params::default();
    for (there, inside, beyond, stock, want) in [(true, true, 0.9f32, 255u8, (-1f32).exp()), (true, false, 0.25, 255, 0.5), (false, true, 0.9, 51, 0.2)] {
        (0..256).for_each(|i| {
            numbers.put(i, 0);
            over.put(i, 0);
        });
        numbers.put(580 / 4, beyond.to_bits());
        let place = if inside { [0.5f32, 0.5, 2.0] } else { [2.0, 2.0, 0.0] };
        (0..).zip(place).for_each(|(i, v)| over.put((528 + 16 * i) / 4 + 3, v.to_bits()));
        let f = Frame { to_sun: [0., 0., -1.], ..frame(Lane::Sun, &params, 120, 1.0) };
        let mut words = f.words();
        words[word::SUN_BOUND] = sun_bound::CLOUDS_WANTED | if there { sun_bound::CLOUDS } else { 0 };
        words[word::CLOUD_TEXTURE] = PICTURE;
        let mut sun = [0; SUN_BUFFERS];
        (sun[6], sun[7]) = (numbers.va, over.va);
        let stock = b.plain(Lane::Sun.format(), &[stock]);
        let reads = [(&depth, DXGI_FORMAT_R32_FLOAT), (&facing, DXGI_FORMAT_R8G8B8A8_UNORM), (&stock, Lane::Sun.format())];
        let given = Given { program: Program::Sun, words, sun, bounce: [Handle::default(); BOUNCE_TABLES] };
        let rows = b.run(&f, &given, &scene, reads, Some(&picture), 1).0;
        let is = rows.iter().map(|&v| f32::from(v) / 255.).sum::<f32>() / 1024.;
        assert!((is - want).abs() < 0.02, "{there} {inside}: {is}, not {want}");
    }
}
