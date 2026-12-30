//! The memory of structures and its books, sizes, and the programs that unpack geometry against what a processor makes of the same bytes.
//! (Builds and what rays hit: `structures_tests.rs`.)
use super::*;
use crate::render::testgpu::{Gpu, committed};

fn rays() -> Option<(Gpu, Rays)> {
    let gpu = Gpu::get()?;
    let rays = Rays::new(&gpu.device, &crate::render::mapper::Mapper::new(&gpu.device).unwrap()).expect("structures for rays");
    Some((gpu, rays))
}

/// What builds work in, and a structure apart from the others, are in the log's line of what is on the card.
#[test]
fn buffers_for_builds_are_counted() {
    let Some(gpu) = Gpu::get() else { return };
    let books = crate::render::ours::tests::own_books();
    let both = [own_buffer(&gpu.device, 100_000).unwrap(), structure_buffer(&gpu.device, 70_000).unwrap()];
    assert_eq!(books.of(crate::render::ours::Kind::Rays), [2, 4 << 16, 0]);
    drop(both);
    assert_eq!(books.of(crate::render::ours::Kind::Rays), [0; 3]);
}

#[test]
fn nothing_of_the_engines_can_lie_at_a_structures_number() {
    let Some((gpu, r)) = rays() else { return };
    let at = r.structures.va;
    assert!(at >= ENGINES || (r._numbers.is_some() && Numbers::keep(at + SPAN / 2, 1 << 16).is_none()), "{at:#x}");
    // Where something lies already another place is found.
    let mapper = crate::render::mapper::Mapper::new(&gpu.device).unwrap();
    let mut taken = None;
    let (field, _numbers) = apart(|| {
        let field = Field::new(&gpu.device, &mapper, SPAN, false)?;
        if taken.is_none() && field.va < ENGINES {
            taken = Some((field.va, Numbers::keep(field.va + SPAN / 2, 1 << 16)));
        }
        Ok(field)
    })
    .unwrap();
    assert!(taken.is_none_or(|(first, _)| first != field.va));
}

#[test]
fn memory_goes_to_who_gives_it_back() {
    let Some((gpu, r)) = rays() else { return };
    let quiet = r.structures.bytes().0;
    let a = r.take(1000).unwrap();
    let b = r.take(300).unwrap();
    assert!(r.holds(a) && r.holds(b) && !r.holds(0) && !r.holds(a.wrapping_sub(1 << 40)));
    assert_eq!((a % ALIGN, b % ALIGN, r.at(a), r.at(b), r.at(a + 256)), (0, 0, Some((1000, None)), Some((300, None)), None));
    // It is dealt out again only when no list can use it any more.
    assert!(r.given_back(a, "") && !r.given_back(0x1234_5600, ""));
    assert_eq!(r.at(a), None);
    assert_ne!(r.take(1000).unwrap(), a);
    (0..=super::super::field::FRAMES).for_each(|_| r.frame());
    assert_eq!(r.take(1000).unwrap(), a);

    // A stretch the engine deals out: pieces are its own to give back, the whole is ours.
    let stretch = r.take_stretch(1 << 20).unwrap();
    assert_eq!(r.at(stretch), None);
    assert!(r.piece(stretch, 4096) && r.piece(stretch + 8192, 256) && !r.piece(0x7000, 16));
    assert_eq!(r.at(stretch + 8192), Some((256, None)));
    assert!(r.whereabouts(stretch + 8192 + 128).ends_with("128 bytes into one of 256") && r.whereabouts(stretch + 65536 - 256).contains("dealt out to nobody"));
    assert!(!r.given_back(stretch + 8192, ""), "the engine's books have to hear of it");
    assert!(r.whereabouts(stretch + 8192).ends_with("given back 0 frames ago"));
    assert_eq!(r.at(stretch + 8192), None);
    assert!(r.piece(stretch + 8192, 512));
    assert!(!r.given_back(stretch, ""), "its first piece");
    assert!(r.given_back(stretch, ""), "all of it");
    assert_eq!(r.at(stretch + 8192), None);

    for at in [b, a] {
        r.given_back(at, "");
    }
    (0..=super::super::field::FRAMES).for_each(|_| r.frame());
    // (The second thousand is still taken.)
    assert_eq!(r.structures.bytes().0, quiet + 1024, "{}", r.line());
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The engine's cubes and quads take their memory through a function that ends the game if it gets no address.
#[test]
fn with_ray_tracing_off_only_who_can_go_on_without_memory_gets_none() {
    let Some((_gpu, mut r)) = rays() else { return };
    assert_eq!([r.room_for(1000, true), r.room_for(1000, false), r.room_for(0, true)], [Some(1000), Some(1000), Some(0)]);
    r.on = false;
    // A quad as the engine describes it: two triangles.
    let quad = triangles([NUMBERS_16, FLOATS_3], [6, 4], 0x1000, 0x2000, 12);
    let of = Inputs { kind: BOTTOM, flags: FAST_TRACE, count: 1, layout: 0, at: std::ptr::from_ref(&quad) as u64 };
    // SAFETY: descriptions of the test's own.
    let bytes = unsafe { r.sizes_of(std::ptr::from_ref(&of) as usize) }[0];
    assert_eq!((bytes, r.room_for(bytes, false)), (0, None), "a piece of the stretch: the engine goes on without");
    let least = r.room_for(bytes, true).expect("the heap for everything");
    let at = r.take(least).unwrap();
    assert!(least > 0 && at != 0 && r.at(at) == Some((least, None)));
    assert!(r.given_back(at, ""), "the engine's own heap does not hear of it");
    assert_eq!([r.room_for(1000, true), r.room_for(1000, false)], [Some(1000); 2], "structures of instances have a size");
}

/// The API's description of a geometry of triangles with the engine's formats in it.
pub(super) fn triangles(formats: [u32; 2], counts: [u32; 2], numbers_at: u64, corners_at: u64, stride: u64) -> Geometry {
    let both = |a: [u32; 2]| u64::from(a[0]) | u64::from(a[1]) << 32;
    Geometry([1 << 32, 0, both(formats), both(counts), numbers_at, corners_at, stride])
}

/// What the builder is told of a geometry.
fn told(desc: &D3D12_RAYTRACING_GEOMETRY_DESC) -> String {
    // SAFETY: the kind says which of the two it is.
    let text = unsafe {
        if desc.Type == D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS {
            let b = desc.Anonymous.AABBs;
            format!("{} boxes at {:x} each {}", b.AABBCount, b.AABBs.StartAddress, b.AABBs.StrideInBytes)
        } else {
            let (t, c) = (desc.Anonymous.Triangles, desc.Anonymous.Triangles.VertexBuffer);
            let numbers = format!("{} numbers of {} at {:x}", t.IndexCount, t.IndexFormat.0, t.IndexBuffer);
            format!("{numbers}, {} corners of {} at {:x} each {}, moved by {:x}", t.VertexCount, t.VertexFormat.0, c.StartAddress, c.StrideInBytes, t.Transform3x4)
        }
    };
    format!("{text}, flags {}", desc.Flags.0)
}

/// The engine's records of geometries that have something and lack what it is made of, and of some that have nothing.
fn with_nothing_to_build() -> (Vec<(&'static str, Geometry)>, Vec<(&'static str, Geometry)>) {
    let boxes = |count: u64, stride: u64| Geometry([1 | 1 << 32, count, 0x40, stride, 0, 0, 0]);
    let lacking = vec![
        ("no corners", triangles([NUMBERS_16, FLOATS_3], [300, 0], 0x10, 0x20, 12)),
        ("no bytes from one to the next", triangles([NUMBERS_32, FLOATS_3], [300, 200], 0x10, 0x20, 0)),
        ("the same, turned", triangles([NUMBERS_16, FLOATS_3], [300, 200], 0x10, 0x20, 0x8000)),
        ("corners that count themselves", triangles([0, FLOATS_3], [0, 200], 0, 0x20, 0)),
        ("the engine's formats", triangles([PACKED, SMALL], [300, 0], 0x10, 0x20, 8)),
        ("the engine's formats, turned", triangles([PACKED, SMALL], [300, 0], 0x10, 0x20, 0x8008)),
        ("too few numbers for a triangle", triangles([NUMBERS_16, FLOATS_3], [2, 0], 0x10, 0x20, 12)),
        ("corners that have numbers, and none of those", triangles([NUMBERS_16, FLOATS_3], [0, 200], 0, 0x20, 12)),
        ("the same, no byte apart", triangles([NUMBERS_32, FLOATS_3], [0, 200], 0, 0x20, 0)),
    ];
    let empty = vec![
        ("no triangles", triangles([NUMBERS_16, FLOATS_3], [0, 0], 0, 0, 12)),
        ("no corners that count themselves", triangles([0, SMALL], [0, 0], 0, 0x20, 8)),
        ("too few of them", triangles([0, FLOATS_3], [0, 2], 0, 0x20, 12)),
        ("no boxes", boxes(0, 0)),
    ];
    (lacking, empty)
}

/// Where there is nothing to build the builder is told of one triangle (or box) that is a point: at an address of ours, so that it looks for nothing at address
/// 0, and one, so that it divides by no nought. In our own books it stays empty, and cannot pass for a real single triangle.
#[test]
fn a_geometry_with_nothing_to_build_is_told_as_a_point() {
    let (lacking, empty) = with_nothing_to_build();
    let mut all = Vec::new();
    for (what, g) in lacking {
        let none = g.without_corners().unwrap_or_else(|| panic!("{what}: taken for a good one"));
        assert_eq!((none.bytes()[1], none.turned()), (0, false), "{what}");
        assert!(none.without_corners().is_none(), "{what}: said once");
        all.push((what, none));
    }
    for (what, g) in empty {
        assert!(g.without_corners().is_none(), "{what}: it lacks nothing");
        all.push((what, g));
    }
    let real = triangles([0, FLOATS_3], [0, 3], 0, 0x20, 12);
    let sum = |g: &Geometry| Inputs::new(BOTTOM, ALLOW_UPDATE, 1, 0).sum(&[*g]);
    for (what, g) in &all {
        assert_eq!((g.triangles(), g.unpacked()[0]), (0, 0), "{what}: nothing to read");
        let is = told(&g.for_builder([0x100, 0x200, 0x300], 0x900));
        let one = "0 numbers of 0 at 0, 3 corners of 6 at 900 each 12, moved by 0, flags 1";
        assert_eq!(is, if g.of_triangles() { one } else { "1 boxes at 900 each 24, flags 1" }, "{what}");
        assert_ne!(sum(g), sum(&real), "{what}: an update from the one to the other is none D3D12 allows");
    }
    let good = [
        triangles([NUMBERS_16, FLOATS_3], [300, 200], 0x10, 0x20, 12),
        triangles([0, FLOATS_3], [0, 200], 0, 0x20, 12),
        triangles([PACKED, SMALL], [300, 200], 0x10, 0x20, 0x8008),
        Geometry([1 | 1 << 32, 5, 0x40, 24, 0, 0, 0]),
        // (Five boxes at one place, which D3D12 allows: "The stride can be 0".)
        Geometry([1 | 1 << 32, 5, 0x40, 0, 0, 0, 0]),
    ];
    assert_eq!(good.map(|g| g.bytes()[1]), [2400, 2400, 1600, 5 * 24, 24]);
    for g in good.iter().chain([&real]) {
        assert!(g.without_corners().is_none());
        assert_eq!(told(&g.for_builder([0x100, 0x200, 0x300], 0x900)), told(&g.for_card([0x100, 0x200, 0x300])), "nothing changes for those");
    }
    let boxes = |count: u64| Geometry([1 | 1 << 32, count, 0x40, 24, 0, 0, 0]);
    assert_ne!(sum(&boxes(5)), sum(&boxes(3)), "an update keeps how many there are");
}

/// The log's line about one that lacks something says which case it is. One with an address where there is memory may be a real one, which rays now miss.
#[test]
fn what_a_geometry_lacks_is_said() {
    let counted = triangles([NUMBERS_16, FLOATS_3], [300, 0], 0x10, 0x20, 12);
    let rest = "100 triangles, 300 numbers of format 57 at 0x10, 0 corners of format 6 at 0x20, 12 bytes from one to the next";
    assert_eq!(counted.lacks(true), format!("no corners are counted, but there is memory at their address: it may be a real one that rays miss now; {rest}"));
    assert_eq!(counted.lacks(false), format!("no corners are counted, and there is no memory at their address; {rest}"));
    let begins = |g: Geometry, with: &str| assert!(g.lacks(true).starts_with(with), "{}", g.lacks(true));
    begins(triangles([NUMBERS_16, FLOATS_3], [300, 200], 0x10, 0x20, 0x8000), "its corners lie no byte apart; 100 triangles");
    begins(triangles([NUMBERS_16, FLOATS_3], [0, 200], 0, 0x20, 12), "its corners have numbers, and there are none; 0 triangles");
}

/// Structures some of whose geometries have nothing in them, built and brought up to date.
fn builds_with_nothing_in_it(gpu: &Gpu) {
    let device: ID3D12Device5 = gpu.device.cast().unwrap();
    let input = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 4096, D3D12_RESOURCE_FLAG_NONE);
    // SAFETY: a plain question.
    let at = unsafe { input.GetGPUVirtualAddress() };
    let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    gpu.write_buffer(&input, 0, &bytes(&[0.0f32, 0.0, 5.0, 1.0, 0.0, 5.0, 0.0, 1.0, 5.0].map(f32::to_bits)));
    gpu.write_buffer(&input, 0x40, &bytes(&[1 << 16, 2]));
    gpu.write_buffer(&input, 0x80, &bytes(&[0.0f32, 0.0, 5.0, 1.0, 1.0, 6.0].map(f32::to_bits)));
    gpu.write_buffer(&input, 0x100, &bytes(&POINT));
    let (good, boxed) = (triangles([NUMBERS_16, FLOATS_3], [3, 3], 0x10, 0x20, 12), Geometry([1 | 1 << 32, 1, 0x40, 24, 0, 0, 0]));
    let (lacking, empty) = with_nothing_to_build();
    let nothing = lacking.into_iter().map(|(what, g)| (what, g.without_corners().unwrap())).chain(empty);
    for (what, none) in nothing {
        let full = if none.of_triangles() { good } else { boxed };
        for all in [vec![full, none], vec![none, full], vec![full, none, none, full], vec![none], vec![none, none]] {
            println!("{what}, {} of {}", all.iter().filter(|g| **g == none).count(), all.len());
            let places = |g: &Geometry| if *g == none { [0; 3] } else if g.of_triangles() { [0, at + 0x40, at] } else { [0, 0, at + 0x80] };
            let descs: Vec<_> = all.iter().map(|g| g.for_builder(places(g), at + 0x100)).collect();
            let of = |flags| inputs(BOTTOM, ALLOW_UPDATE | FAST_TRACE | flags, descs.len() as u32, 0, &descs);
            let [bytes, notes, again] = ask(&device, &of(0));
            let (structure, scratch) = (structure_buffer(&gpu.device, bytes).unwrap(), own_buffer(&gpu.device, notes.max(again)).unwrap());
            for flags in [0, PERFORM_UPDATE] {
                // SAFETY: a list of the test's own, run to its end before anything it names goes.
                gpu.run(|l| unsafe {
                    let to = structure.GetGPUVirtualAddress();
                    let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                        DestAccelerationStructureData: to,
                        Inputs: of(flags),
                        SourceAccelerationStructureData: if flags != 0 { to } else { 0 },
                        ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
                    };
                    l.BuildRaytracingAccelerationStructure(&desc, None);
                    barrier(l);
                });
            }
        }
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Windows' own software card divides by how many triangles a geometry has where another beside it has some, and ends the process (0xC0000094, at the first
/// build). Whether any driver does the like is not known. (In a process of its own, which is the one that ends; then on this PC's card, where tests may use it.)
#[test]
fn any_card_builds_a_structure_with_nothing_in_some_of_its_geometries() {
    const CHILD: &str = "LEONIDA_NATIVE_TEST_NOTHING_IN_IT";
    if std::env::var_os(CHILD).is_some() {
        builds_with_nothing_in_it(&Gpu::software());
        println!("all built");
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "render::rays::tests::any_card_builds_a_structure_with_nothing_in_some_of_its_geometries", "--nocapture", "--test-threads=1"]);
    let ended = child.env(CHILD, "1").output().unwrap();
    let said = String::from_utf8_lossy(&ended.stdout);
    assert!(ended.status.success() && said.contains("all built"), "{:#x?}, the last: {:?}", ended.status.code(), said.lines().rev().take(3).collect::<Vec<_>>());
    if let Some(gpu) = Gpu::get() {
        builds_with_nothing_in_it(&gpu);
    }
}

/// A ray for each of four places along x, two apart: how far away it hit, and what (a hundred numbers of geometries, and their triangles or boxes).
const LOOKS: &str = "
    RaytracingAccelerationStructure scene : register(t0);
    RWByteAddressBuffer o : register(u0);
    [RootSignature(\"SRV(t0), UAV(u0)\")] [numthreads(4, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        RayDesc ray;
        ray.Origin = float3(2 * n + 0.25, 0.25, -10);
        ray.Direction = float3(0, 0, 1);
        ray.TMin = 0;
        ray.TMax = 1000;
        RayQuery<RAY_FLAG_FORCE_OPAQUE> q;
        q.TraceRayInline(scene, 0, 0xff, ray);
        uint2 hit = 0;
        while (q.Proceed())
            if (q.CandidateType() == CANDIDATE_PROCEDURAL_PRIMITIVE) q.CommitProceduralPrimitiveHit(20);
        if (q.CommittedStatus() != COMMITTED_NOTHING) hit = uint2(asuint(q.CommittedRayT()), 1 + q.CommittedGeometryIndex() * 100 + q.CommittedPrimitiveIndex());
        o.Store2(8 * n, hit);
    }";

/// The program that looks, and where it writes what it saw.
struct Looks(ID3D12RootSignature, ID3D12PipelineState, ID3D12Resource);

impl Looks {
    fn new(gpu: &Gpu, code: &[u8]) -> Looks {
        let out = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        // SAFETY: plain creations; the description lives for the call.
        unsafe {
            let signature: ID3D12RootSignature = gpu.device.CreateRootSignature(0, code).unwrap();
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            };
            let program = gpu.device.CreateComputePipelineState(&desc).unwrap();
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            Looks(signature, program, out)
        }
    }

    /// The rays of `list` go through the structure of instances at `top`, which is built.
    fn at(&self, list: &ID3D12GraphicsCommandList7, top: u64) {
        // SAFETY: an open list of the test's; a program of the test's with its two parameters.
        unsafe {
            list.SetComputeRootSignature(&self.0);
            list.SetPipelineState(&self.1);
            list.SetComputeRootShaderResourceView(0, top);
            list.SetComputeRootUnorderedAccessView(1, self.2.GetGPUVirtualAddress());
            list.Dispatch(1, 1, 1);
            barrier(list);
        }
    }

    fn seen(&self, gpu: &Gpu) -> [(f32, u32); 4] {
        let words: Vec<u32> = gpu.read_buffer(&self.2, 0, 32).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        std::array::from_fn(|n| (f32::from_bits(words[2 * n]), words[2 * n + 1]))
    }
}

/// Builds a structure of these geometries on `gpu`, `true`: as an update of what was there, and says after each what four rays hit. `of` gets the address of
/// a buffer with a triangle over the first ray 15 away (at 0x100), one over the second 16 away (at 0x200), the numbers 0, 1, 2 in 16 bits (at 0x400), and a
/// box over the third ray (at 0x500). `None`: this card traces no rays, or there is no compiler.
fn traced(gpu: &Gpu, of: impl Fn(u64) -> Vec<(bool, Vec<D3D12_RAYTRACING_GEOMETRY_DESC>)>) -> Option<Vec<[(f32, u32); 4]>> {
    if crate::render::card::rays_of(&gpu.device) < D3D12_RAYTRACING_TIER_1_1.0 {
        println!("skipped: no rays on this card");
        return None;
    }
    let code = crate::render::pipelines::tests::compiled("cs_6_5", LOOKS)?;
    let device: ID3D12Device5 = gpu.device.cast().unwrap();
    let floats = |all: &[f32]| all.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let triangle = |x: f32, z: f32| floats(&[x, 0.0, z, x + 1.0, 0.0, z, x, 1.0, z]);
    let input = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 4096, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&input, 0x100, &triangle(0.0, 5.0));
    gpu.write_buffer(&input, 0x200, &triangle(2.0, 6.0));
    gpu.write_buffer(&input, 0x400, &[0, 0, 1, 0, 2, 0, 0, 0]);
    gpu.write_buffer(&input, 0x500, &floats(&[4.0, 0.0, 5.0, 5.0, 1.0, 6.0]));
    // What stands for none (at 0x600).
    gpu.write_buffer(&input, 0x600, &POINT.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    let looks = Looks::new(gpu, &code);
    // SAFETY: plain creations and queries, lists of our own that are run to their end before anything of theirs goes.
    unsafe {
        let rounds = of(input.GetGPUVirtualAddress());
        let flags = ALLOW_UPDATE | FAST_TRACE;
        let sizes: Vec<_> = rounds.iter().map(|(_, all)| ask(&device, &inputs(BOTTOM, flags, all.len() as u32, 0, all))).collect();
        let most = |n: usize| sizes.iter().map(|s| s[n]).max().unwrap();
        let bottom = structure_buffer(&gpu.device, most(0)).unwrap();
        let of_top = inputs(TOP, FAST_TRACE, 1, ALIGN, &[]);
        let [bytes, notes, _] = ask(&device, &of_top);
        let top = structure_buffer(&gpu.device, bytes).unwrap();
        let notes = own_buffer(&gpu.device, most(1).max(most(2)).max(notes)).unwrap();
        let at = bottom.GetGPUVirtualAddress();
        let words: Vec<u8> = [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits).into_iter().chain([0xff << 24, 0, at as u32, (at >> 32) as u32]).flat_map(u32::to_le_bytes).collect();
        gpu.write_buffer(&input, 0x800, &words);
        let mut hits = Vec::new();
        for (again, all) in &rounds {
            gpu.run(|list| {
                let build = |to: u64, inputs, from: u64| {
                    let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                        DestAccelerationStructureData: to,
                        Inputs: inputs,
                        SourceAccelerationStructureData: from,
                        ScratchAccelerationStructureData: notes.GetGPUVirtualAddress(),
                    };
                    list.BuildRaytracingAccelerationStructure(&desc, None);
                    barrier(list);
                };
                build(at, inputs(BOTTOM, flags | if *again { PERFORM_UPDATE } else { 0 }, all.len() as u32, 0, all), if *again { at } else { 0 });
                build(top.GetGPUVirtualAddress(), inputs(TOP, FAST_TRACE, 1, input.GetGPUVirtualAddress() + 0x800, &[]), 0);
                looks.at(list, top.GetGPUVirtualAddress());
            });
            hits.push(looks.seen(gpu));
        }
        Some(hits)
    }
}

/// One point stands for none, a triangle or a box: beside a full one, in front of it, behind it and alone, in a first build and in an update. The full one is hit and keeps its own number, the other never is. (A count of 0 beside a full one ends the
/// process on Windows' software card, 10.0.26100.10248: a division by zero.)
fn points_stand_for_none(gpu: &Gpu) {
    let triangle = |at: u64| triangles([0, FLOATS_3], [0, 3], 0, 0x20, 12).for_builder([0, 0, at], 0);
    let a_box = |at: u64| Geometry([1 | 1 << 32, 1, 0x40, 24, 0, 0, 0]).for_builder([0, 0, at], 0);
    let no_triangle = |at: u64| triangles([NUMBERS_16, FLOATS_3], [0, 0], 0, 0, 12).for_builder([0; 3], at + 0x600);
    let no_box = |at: u64| Geometry([1 | 1 << 32, 0, 0x40, 24, 0, 0, 0]).for_builder([0; 3], at + 0x600);
    let miss = (0.0, 0);
    let twice = |all: Vec<D3D12_RAYTRACING_GEOMETRY_DESC>| vec![(false, all.clone()), (true, all)];
    let Some(hits) = traced(gpu, |at| twice(vec![no_triangle(at), triangle(at + 0x100), no_triangle(at), triangle(at + 0x200), no_triangle(at)])) else { return };
    assert_eq!(hits, [[(15.0, 101), (16.0, 301), miss, miss]; 2]);
    assert_eq!(traced(gpu, |at| twice(vec![no_triangle(at)])).unwrap(), [[miss; 4]; 2], "alone");
    assert_eq!(traced(gpu, |at| twice(vec![no_box(at), a_box(at + 0x500), no_box(at)])).unwrap(), [[miss, miss, (20.0, 101), miss]; 2], "boxes");
    assert_eq!(traced(gpu, |at| twice(vec![no_box(at)])).unwrap(), [[miss; 4]; 2], "a box alone");
    // Three boxes at one place, with no byte from one to the next: D3D12 allows that. (Which of the three is hit is not said.)
    let same = |at: u64| Geometry([1 | 1 << 32, 3, 0x40, 0, 0, 0, 0]).for_builder([0, 0, at + 0x500], 0);
    let hits = traced(gpu, |at| twice(vec![no_box(at), same(at)])).unwrap();
    assert!(hits.iter().all(|h| (h[0], h[1], h[2].0, h[3]) == (miss, miss, 20.0, miss) && (101..104).contains(&h[2].1)), "{hits:?}");
    // Its corners go and come back: built anew each time.
    let hits = traced(gpu, |at| [true, false, true].map(|some| (false, vec![triangle(at + 0x200), if some { triangle(at + 0x100) } else { no_triangle(at) }])).into()).unwrap();
    assert_eq!(hits, [[(15.0, 101), (16.0, 1), miss, miss], [miss, (16.0, 1), miss, miss], [(15.0, 101), (16.0, 1), miss, miss]]);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn points_stand_for_none_on_the_software_card() {
    points_stand_for_none(&Gpu::software());
}

#[test]
fn points_stand_for_none_on_the_card() {
    let Some(gpu) = Gpu::get() else { return };
    points_stand_for_none(&gpu);
}

/// What stands for nothing takes nobody else away: not a full one of its own structure, and not the instance of another in front of it or behind it. (Many
/// builds of each: with "inactive" triangles, whose x is no number, the software card lost the one behind in some 3 of 100, and only where nothing else was in
/// the structure. That card also loses a full one in one of a thousand builds or so, where nothing empty is near: so many may be wrong.)
fn points_take_nobody_away(gpu: &Gpu, may_be_wrong: usize) {
    let (mut builds, mut wrong) = (0, Vec::new());
    let Some(code) = crate::render::pipelines::tests::compiled("cs_6_5", LOOKS) else { return };
    let looks = Looks::new(gpu, &code);
    let floats = |all: &[f32]| all.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let input = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 4096, D3D12_RESOURCE_FLAG_NONE);
    for (at, x) in [(0, 0.0), (0x40, 4.0)] {
        gpu.write_buffer(&input, at, &floats(&[x, 0.0, 5.0, x + 1.0, 0.0, 5.0, x, 1.0, 5.0]));
    }
    gpu.write_buffer(&input, 0x100, &POINT.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    // SAFETY: plain creations and questions, and lists of the test's own that are run to their ends before anything of theirs goes.
    unsafe {
        let at = input.GetGPUVirtualAddress();
        let memory = || structure_buffer(&gpu.device, 1 << 16).unwrap();
        let notes = own_buffer(&gpu.device, 1 << 16).unwrap();
        let build = |l: &ID3D12GraphicsCommandList7, to: &ID3D12Resource, inputs| {
            let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: to.GetGPUVirtualAddress(),
                Inputs: inputs,
                SourceAccelerationStructureData: 0,
                ScratchAccelerationStructureData: notes.GetGPUVirtualAddress(),
            };
            l.BuildRaytracingAccelerationStructure(&desc, None);
            barrier(l);
        };
        let full = |a: u64| triangles([0, FLOATS_3], [0, 3], 0, 0x20, 12).for_builder([0, 0, at + a], 0);
        let (left, right) = (full(0), full(0x40));
        let other = memory();
        gpu.run(|l| build(l, &other, inputs(BOTTOM, FAST_TRACE, 1, 0, &[full(0)])));
        for (of, none) in [("triangles", triangles([0, FLOATS_3], [0, 0], 0, 0x20, 12)), ("boxes", Geometry([1 | 1 << 32, 0, 0x40, 24, 0, 0, 0]))] {
            let none = none.for_builder([0; 3], at + 0x100);
            // (n: nothing, l and r: full ones on the first ray and on the third. The two kinds may not be mixed.)
            for order in ["n", "nn", "nnnn", "ln", "nl", "nln", "lnr", "nnnl", "rnnl"].into_iter().filter(|o| of == "triangles" || !o.contains(['l', 'r'])) {
                let geometries: Vec<_> = order.chars().map(|c| match c { 'l' => left, 'r' => right, _ => none }).collect();
                let sees = |c| order.find(c).map_or((0.0, 0), |n| (15.0, 1 + 100 * n as u32));
                for in_front in [true, false] {
                    let (bottom, top) = (memory(), memory());
                    let instance = |x: f32, of: &ID3D12Resource| {
                        let of = of.GetGPUVirtualAddress();
                        let rows = [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
                        [&rows[..], &[0xff << 24, 0, of as u32, (of >> 32) as u32]].concat()
                    };
                    let both = if in_front { [instance(0.0, &bottom), instance(2.0, &other)] } else { [instance(2.0, &other), instance(0.0, &bottom)] };
                    gpu.write_buffer(&input, 0x400, &both.concat().iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
                    for time in 0..if order.contains(['l', 'r']) { 30 } else { 200 } {
                        gpu.run(|l| {
                            build(l, &bottom, inputs(BOTTOM, FAST_TRACE, geometries.len() as u32, 0, &geometries));
                            build(l, &top, inputs(TOP, FAST_TRACE, 2, at + 0x400, &[]));
                            looks.at(l, top.GetGPUVirtualAddress());
                        });
                        builds += 1;
                        let (seen, want) = (looks.seen(gpu), [sees('l'), (15.0, 1), sees('r'), (0.0, 0)]);
                        if seen != want {
                            wrong.push(format!("{of} {order}, in front {in_front}, {time}: {seen:?} for {want:?}"));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.len() <= may_be_wrong, "{} of {builds} builds: {wrong:#?}", wrong.len());
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn points_take_nobody_away_on_the_software_card() {
    points_take_nobody_away(&Gpu::software(), 2);
}

#[test]
fn points_take_nobody_away_on_the_card() {
    let Some(gpu) = Gpu::get().filter(|gpu| crate::render::card::rays_of(&gpu.device) >= D3D12_RAYTRACING_TIER_1_1.0) else { return };
    points_take_nobody_away(&gpu, 0);
}

/// Lists of instances as the engine writes them, through the program that looks them up, built and brought up to date: one of a structure that is there, one that
/// names none, one of a structure nobody has built, one of something that is not ours, and one that lies nowhere. What the builder gets for the last four is an
/// instance of the structure with nothing in it, that no ray looks at. (`may_be_wrong`: see [`points_take_nobody_away`].)
fn builds_with_instances_of_nothing(gpu: &Gpu, may_be_wrong: usize) {
    let mut wrong = Vec::new();
    let Some(code) = crate::render::pipelines::tests::compiled("cs_6_5", LOOKS) else { return };
    let looks = Looks::new(gpu, &code);
    let (signature, programs) = programs(&gpu.device).unwrap();
    let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    let input = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 16384, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&input, 0, &bytes(&[0.0f32, 0.0, 5.0, 1.0, 0.0, 5.0, 0.0, 1.0, 5.0].map(f32::to_bits)));
    gpu.write_buffer(&input, 0x100, &bytes(&POINT));
    let words = |b: &ID3D12Resource, at: u64, n: u64| gpu.read_buffer(b, at, 4 * n).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<u32>>();
    // SAFETY: plain creations and questions, and lists of the test's own that are run to their ends before anything of theirs goes.
    unsafe {
        let at = input.GetGPUVirtualAddress();
        let good = [triangles([0, FLOATS_3], [0, 3], 0, 0x20, 12).for_builder([0, 0, at], 0)];
        let none = [triangles([0, FLOATS_3], [0, 0], 0, 0x20, 12).for_builder([0; 3], at + 0x100)];
        // The structures' memory as the program knows it: the good one at its beginning, and nothing built at the second place.
        let memory = structure_buffer(&gpu.device, 1 << 16).unwrap();
        let apart = structure_buffer(&gpu.device, 1 << 16).unwrap();
        let notes = own_buffer(&gpu.device, 1 << 16).unwrap();
        let [ours, empty] = [&memory, &apart].map(|b| b.GetGPUVirtualAddress());
        let [table, copy, pool, left] = [256, 8192, 4096, 256].map(|bytes| own_buffer(&gpu.device, bytes).unwrap());
        gpu.write_buffer(&table, 0, &bytes(&[&[256u32][..], &[NOWHERE; 63]].concat()));
        gpu.write_buffer(&left, 0, &[0; 32]);
        let build = |l: &ID3D12GraphicsCommandList7, to: u64, from: u64, inputs| {
            let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: to,
                Inputs: inputs,
                SourceAccelerationStructureData: from,
                ScratchAccelerationStructureData: notes.GetGPUVirtualAddress(),
            };
            l.BuildRaytracingAccelerationStructure(&desc, None);
            barrier(l);
        };
        gpu.run(|l| {
            build(l, ours, 0, inputs(BOTTOM, FAST_TRACE, 1, 0, &good));
            build(l, empty, 0, inputs(BOTTOM, FAST_TRACE, 1, 0, &none));
        });
        let instance = |x: f32, of: u64| {
            let rows = [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
            // (Seen by all rays, its number, the way its hits go, and flags.)
            [&rows[..], &[0xff << 24 | 7, 5 << 24 | 0x1234, of as u32, (of >> 32) as u32]].concat()
        };
        let (good, none, unbuilt, elsewhere, nowhere) = (instance(2.0, ours), instance(0.0, 0), instance(4.0, ours + 256), instance(6.0, 0x10_0000), instance(f32::NAN, ours));
        // One that is nothing but noughts, and one with what is left of something else in its rows. (Such ones took every good one away on the software card.)
        let (blank, far) = (vec![0; 16], [&[3e38f32.to_bits(); 12][..], &unbuilt[12..]].concat());
        let mut counted = [0u32; 5];
        for (what, all, not) in [
            ("one there", vec![&good], [0, 0, 0, 0]),
            ("all kinds", vec![&none, &good, &unbuilt, &elsewhere, &nowhere], [1, 1, 1, 1]),
            ("none in front", vec![&none, &good], [1, 0, 0, 0]),
            ("one not built yet behind", vec![&good, &unbuilt], [0, 1, 0, 0]),
            ("nothing but none", vec![&none, &unbuilt], [1, 1, 0, 0]),
            ("rows that are none", vec![&blank, &good, &far, &blank], [2, 1, 0, 0]),
            // (More than one group of the program takes.)
            ("a hundred", [vec![&none; 99], vec![&good]].concat(), [99, 0, 0, 0]),
        ] {
            println!("{what}");
            // (Memory of its own each time: over what is left of another structure the software card loses one that is there now and then, whatever it is.)
            let top = structure_buffer(&gpu.device, 1 << 16).unwrap();
            gpu.write_buffer(&input, 0x400, &bytes(&all.iter().flat_map(|i| i.iter().copied()).collect::<Vec<_>>()));
            let count = all.len() as u32;
            let sees = if all.iter().any(|i| **i == good) { [(0.0, 0), (15.0, 1), (0.0, 0), (0.0, 0)] } else { [(0.0, 0); 4] };
            for again in [false, true] {
                gpu.run(|l| {
                    l.SetComputeRootSignature(&signature);
                    l.SetPipelineState(&programs[Program::Instances as usize]);
                    let constants = [count, 0, 0, ours as u32, (ours >> 32) as u32, 64, empty as u32, (empty >> 32) as u32];
                    l.SetComputeRoot32BitConstants(0, 8, constants.as_ptr().cast(), 0);
                    l.SetComputeRootShaderResourceView(1, at + 0x400);
                    l.SetComputeRootShaderResourceView(2, table.GetGPUVirtualAddress());
                    [&pool, &copy, &left].into_iter().zip(3..).for_each(|(b, n)| l.SetComputeRootUnorderedAccessView(n, b.GetGPUVirtualAddress()));
                    l.Dispatch(count.div_ceil(64), 1, 1);
                    barrier(l);
                    let to = top.GetGPUVirtualAddress();
                    let flags = ALLOW_UPDATE | FAST_TRACE | if again { PERFORM_UPDATE } else { 0 };
                    build(l, to, if again { to } else { 0 }, inputs(TOP, flags, count, copy.GetGPUVirtualAddress(), &[]));
                    looks.at(l, to);
                });
                if looks.seen(gpu) != sees {
                    wrong.push(format!("{what}, again {again}: {:?}", looks.seen(gpu)));
                }
                counted.iter_mut().zip([&not[..], &[count]].concat()).for_each(|(c, n)| *c += n);
                assert_eq!(words(&left, 0, 5), counted, "{what}: counted by why, and all");
                for (n, i) in all.iter().enumerate() {
                    let got = words(&copy, 64 * n as u64, 16);
                    if **i == good {
                        assert_eq!(got, good, "{what}: nothing changes for that one");
                    } else {
                        let its = [i[12] & 0xff_ffff, i[13], empty as u32, (empty >> 32) as u32];
                        assert_eq!(got[12..], its, "{what}, {n}: its number and where its hits go, no ray's, and the empty structure");
                        let at_the_eye = [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
                        assert_eq!(got[..12], at_the_eye, "{what}, {n}: where it widens nothing, whatever its rows were");
                    }
                }
            }
        }
    }
    assert!(wrong.len() <= may_be_wrong, "{wrong:#?}");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// An instance that names no structure is legal, and Windows' own software card reads at its address nevertheless: the process ends (0xC0000005), with one such
/// instance as with many. Whether any driver does the like is not known. (In a process of its own; then on this PC's card, where tests may use it.)
#[test]
fn any_card_builds_a_structure_of_instances_that_name_none() {
    const CHILD: &str = "LEONIDA_NATIVE_TEST_NONE_NAMED";
    if std::env::var_os(CHILD).is_some() {
        builds_with_instances_of_nothing(&Gpu::software(), 1);
        println!("all built");
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "render::rays::tests::any_card_builds_a_structure_of_instances_that_name_none", "--nocapture", "--test-threads=1"]);
    let ended = child.env(CHILD, "1").output().unwrap();
    let said = String::from_utf8_lossy(&ended.stdout);
    let last = said.lines().rev().take(3).collect::<Vec<_>>();
    assert!(ended.status.success() && said.contains("all built"), "{:#x?}, the last: {last:?} {}", ended.status.code(), String::from_utf8_lossy(&ended.stderr));
    if let Some(gpu) = Gpu::get().filter(|gpu| crate::render::card::rays_of(&gpu.device) >= D3D12_RAYTRACING_TIER_1_1.0) {
        builds_with_instances_of_nothing(&gpu, 0);
    }
}

/// The engine takes as much memory as it is told when it asks. What is built has a triangle of ours in place of each geometry with nothing in it; and where the
/// record says more than there is, it may be there the next time.
#[test]
fn the_engine_is_told_of_enough_for_what_is_built_in_place_of_nothing() {
    let Some((_gpu, r)) = rays() else { return };
    let (lacking, empty) = with_nothing_to_build();
    let good = triangles([NUMBERS_16, FLOATS_3], [300, 200], 0x10, 0x20, 12);
    for (what, g) in lacking.into_iter().chain(empty).filter(|(_, g)| g.of_triangles()) {
        for all in [vec![g; 200], vec![good, g, g]] {
            let of = Inputs::new(BOTTOM, ALLOW_UPDATE, all.len() as u32, all.as_ptr() as u64);
            // SAFETY: a description and geometries of the test's.
            let told = unsafe { r.sizes_of(std::ptr::from_ref(&of) as usize) };
            let numbers = |g: &Geometry| if g.counts().0 != 0 { ALIGN } else { 0 };
            let built: Vec<_> = all.iter().map(|g| g.without_corners().unwrap_or(*g)).map(|g| g.for_builder([0, numbers(&g), ALIGN], ALIGN)).collect();
            let said: Vec<_> = all.iter().map(|g| g.for_card([0, numbers(g), ALIGN])).collect();
            for (way, descs) in [("what is built", built), ("what the record says", said)] {
                let needs = ask(&r.device, &inputs(BOTTOM, ALLOW_UPDATE, descs.len() as u32, 0, &descs));
                assert!(told.iter().zip(needs).all(|(told, needs)| *told >= needs), "{what}, {} of them: {told:?} for {way}, which takes {needs:?}", all.len());
            }
        }
    }
}

#[test]
fn what_is_kept_beside_a_structure_follows_it() {
    let Some((_gpu, r)) = rays() else { return };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let (a, b) = (r.take(4096).unwrap(), r.take(4096).unwrap());
    // SAFETY: the mapping of the test's own.
    let place = |at: u64| unsafe { ((r.places.cpu + ((at - r.structures.va) / ALIGN * 4) as usize) as *const u32).read() };
    assert_eq!((place(a), r.beside(a)), (NOWHERE, None));
    let first = r.built(a, is, 5000, false);
    assert!(first != 0 && first != NOWHERE);
    assert_eq!((place(a), r.beside(a)), (first, Some(first.into())));
    assert_eq!(r.built(a, is, 4900, false), first, "the same place as long as it serves");
    let more = r.built(a, is, 6000, false);
    assert_ne!(more, first);
    r.made_small(a, b);
    assert_eq!((place(b), r.beside(b), r.beside(a), r.at(b)), (more, Some(more.into()), None, Some((4096, Some(Built { small: true, ..is })))));
    // Built, with nothing kept: the list says so, for those who only ask whether there is a structure. Given back, it says there is none.
    assert_eq!((r.built(b, is, 0, false), place(b)), (NOWHERE, UNKEPT));
    // A structure of instances has its bytes beside it, and is none an instance may name.
    let top = r.take(4096).unwrap();
    assert!(r.built(top, is, 100, true) != NOWHERE && r.beside(top).is_some());
    assert_eq!(place(top), NOWHERE);
    // (Not before the card is through with the frames that name it.)
    r.given_back(b, "");
    for _ in 1..super::super::field::FRAMES {
        r.frame();
        assert_eq!(place(b), UNKEPT, "a list of instances on its way still finds it");
    }
    r.frame();
    assert_eq!(place(b), NOWHERE);
    // Pieces of the engine's stretch are dealt out again when it likes. One built at the same place meanwhile stays; one that lies over another
    // ends it at once.
    let stretch = r.take_stretch(1 << 20).unwrap();
    assert!(r.piece(stretch, 1024));
    r.built(stretch, is, 0, false);
    r.given_back(stretch, "");
    assert!(r.piece(stretch, 1024));
    assert_eq!(place(stretch), UNKEPT);
    r.built(stretch, is, 0, false);
    (0..=super::super::field::FRAMES).for_each(|_| r.frame());
    assert_eq!(place(stretch), UNKEPT, "the new one's");
    r.piece(stretch + 1024, 1024);
    r.built(stretch + 1024, is, 0, false);
    r.given_back(stretch + 1024, "");
    assert!(r.piece(stretch + 1536, 1024));
    assert_eq!((place(stretch), place(stretch + 1024)), (UNKEPT, NOWHERE));
    assert_eq!(r.built(0x1230_0000, is, 100, false), NOWHERE, "memory of somebody else");
}

#[test]
fn a_structure_is_as_big_as_what_the_card_takes_for_it() {
    let Some((gpu, r)) = rays() else { return };
    let size = |g: &[Geometry], flags| {
        let of = Inputs::new(BOTTOM, flags, g.len() as u32, g.as_ptr() as u64);
        // SAFETY: a description and geometries of the test's.
        unsafe { r.sizes_of(std::ptr::from_ref(&of) as usize) }
    };
    let plain = triangles([NUMBERS_16, FLOATS_3], [300, 200], 0x10, 0x20, 12);
    let own = triangles([PACKED, SMALL], [300, 200], 0x10, 0x20, 0x8008);
    assert!(own.packed() && own.small() && own.turned() && own.stride() == 8 && own.triangles() == 100);
    let [result, notes, _] = size(&[plain], FAST_TRACE);
    assert!(result > 4096 && notes > 0 && result % ALIGN == 0, "{result} {notes}");
    assert_eq!(size(&[own], FAST_TRACE), size(&[plain], FAST_TRACE), "the engine's formats are a PC's when it is built");
    assert!(size(&[plain, plain], FAST_TRACE)[0] > result);
    assert_eq!(size(&[plain], FAST_TRACE | 0x100), size(&[plain], FAST_TRACE), "flags a PC does not have");
    // Descriptions behind a list of addresses.
    let list = [&raw const plain as u64, &raw const own as u64];
    let of = Inputs { layout: 1, ..Inputs::new(BOTTOM, 0, 2, list.as_ptr() as u64) };
    // SAFETY: as above.
    assert_eq!(unsafe { of.geometries() }, [plain, own]);
    let tops = Inputs::new(TOP, FAST_BUILD, 500, 0x1000);
    assert_eq!(tops.wanted(), FAST_TRACE);
    assert!(r.sizes(&tops, &[])[0] >= 64 * 500);
    // Numbers change from frame to frame, what it is made of does not.
    let sum = |g: Geometry, flags| Inputs::new(BOTTOM, flags, 1, 0).sum(&[g]);
    let mut moved = plain;
    moved.0[5] += 512;
    assert_eq!(sum(plain, 1), sum(moved, 1));
    moved.0[3] += 3;
    assert!(sum(plain, 1) != sum(moved, 1) && sum(plain, 1) != sum(plain, 5));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn what_is_brought_up_to_date_is_built_fast_on_intels_newer_cards() {
    use crate::render::card::{Intel, TEST_INTEL};
    let wanted = |kind, flags| Inputs::new(kind, flags, 1, 0).wanted();
    let moving = ALLOW_UPDATE | FAST_TRACE | ALLOW_COMPACTION;
    let as_asked = || {
        assert_eq!(wanted(BOTTOM, moving), moving);
        assert_eq!(wanted(BOTTOM, moving | PERFORM_UPDATE), moving);
    };
    as_asked();
    for (card, fast) in [(Intel::First, false), (Intel::Other, true)] {
        TEST_INTEL.set(Some(card));
        if fast {
            assert_eq!(wanted(BOTTOM, moving), ALLOW_UPDATE | FAST_BUILD | ALLOW_COMPACTION);
            assert_eq!(wanted(BOTTOM, moving | PERFORM_UPDATE), wanted(BOTTOM, moving), "the first build and an update are of one kind");
        } else {
            as_asked();
        }
        assert_eq!(wanted(BOTTOM, FAST_TRACE), FAST_TRACE, "never updated");
        assert_eq!(wanted(BOTTOM, ALLOW_UPDATE), ALLOW_UPDATE);
        assert_eq!([wanted(TOP, FAST_TRACE | ALLOW_UPDATE), wanted(TOP, FAST_BUILD)], [FAST_TRACE | ALLOW_UPDATE, FAST_TRACE], "of instances");
    }
    TEST_INTEL.set(None);
}

/// The two structures with nothing in them, as the renderer made them: rays go through the one of instances and hit nothing, and through one that names the other
/// in front of a real instance, and hit that alone, even where the mask lets them look at it.
fn the_empty_ones_are_empty(gpu: &Gpu, r: &Rays) -> bool {
    let Some(code) = crate::render::pipelines::tests::compiled("cs_6_5", LOOKS) else { return true };
    let looks = Looks::new(gpu, &code);
    assert!(r.nobody != r.nothing && r.nobody.is_multiple_of(ALIGN) && r.at(r.nobody).is_none());
    let input = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 4096, D3D12_RESOURCE_FLAG_NONE);
    let bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    gpu.write_buffer(&input, 0, &bytes(&[2.0f32, 0.0, 5.0, 3.0, 0.0, 5.0, 2.0, 1.0, 5.0].map(f32::to_bits)));
    let [real, top] = [(); 2].map(|()| structure_buffer(&gpu.device, 1 << 16).unwrap());
    let notes = own_buffer(&gpu.device, 1 << 16).unwrap();
    // SAFETY: plain questions, and lists of the test's own that are run to their ends before anything of theirs goes.
    unsafe {
        let instance = |of: u64| [&[1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits)[..], &[0xff << 24, 0, of as u32, (of >> 32) as u32]].concat();
        gpu.write_buffer(&input, 0x100, &bytes(&[instance(r.nobody), instance(real.GetGPUVirtualAddress())].concat()));
        let build = |l: &ID3D12GraphicsCommandList7, to: &ID3D12Resource, inputs| {
            let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: to.GetGPUVirtualAddress(),
                Inputs: inputs,
                SourceAccelerationStructureData: 0,
                ScratchAccelerationStructureData: notes.GetGPUVirtualAddress(),
            };
            l.BuildRaytracingAccelerationStructure(&desc, None);
            barrier(l);
        };
        let full = [triangles([0, FLOATS_3], [0, 3], 0, 0x20, 12).for_card([0, 0, input.GetGPUVirtualAddress()])];
        gpu.run(|l| looks.at(l, r.nothing));
        let through_nothing = looks.seen(gpu);
        gpu.run(|l| {
            build(l, &real, inputs(BOTTOM, FAST_TRACE, 1, 0, &full));
            build(l, &top, inputs(TOP, FAST_TRACE, 2, input.GetGPUVirtualAddress() + 0x100, &[]));
            looks.at(l, top.GetGPUVirtualAddress());
        });
        let miss = (0.0, 0);
        (through_nothing, looks.seen(gpu)) == ([miss; 4], [miss, (15.0, 1), miss, miss])
    }
}

#[test]
fn the_empty_structure_lies_apart_on_intels_cards() {
    use crate::render::card::{Intel, TEST_INTEL};
    let Some((_gpu, usual)) = rays() else { return };
    assert!(usual.holds(usual.nothing) && usual._nothing.is_none());
    assert!(usual.holds(usual.nobody) && the_empty_ones_are_empty(&_gpu, &usual));
    for card in [Intel::First, Intel::Other] {
        TEST_INTEL.set(Some(card));
        let made = rays();
        TEST_INTEL.set(None);
        let (gpu, r) = made.expect("as before");
        assert!(r.nothing != 0 && !r.holds(r.nothing) && r._nothing.is_some(), "{card:?}");
        assert_eq!((r.nothing % ALIGN, r.at(r.nothing), r.beside(r.nothing)), (0, None, None));
        assert!(!r.holds(r.nobody) && the_empty_ones_are_empty(&gpu, &r), "{card:?}");
        let said = gpu.complaints();
        assert!(said.is_empty(), "{}", said.join(" | "));
    }
}

/// Numbers that look like chance and are the same every time.
fn chance(seed: &mut u64) -> u32 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*seed >> 33) as u32
}

/// Runs one of the programs over bytes: its constants, how many groups, how many words it writes.
fn run(gpu: &Gpu, r: &Rays, which: Program, source: &[u8], words: &[u32], groups: u32, out: usize) -> Vec<u32> {
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, source.len() as u64 + 16, D3D12_RESOURCE_FLAG_NONE);
    let to = own_buffer(&gpu.device, 4 * out as u64 + 256).unwrap();
    gpu.write_buffer(&from, 0, source);
    // SAFETY: buffers of the test's; a program of ours, with its parameters.
    gpu.run(|l| unsafe {
        l.SetComputeRootSignature(&r.signature);
        l.SetPipelineState(r.program(which));
        l.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        l.SetComputeRootShaderResourceView(1, from.GetGPUVirtualAddress());
        l.SetComputeRootShaderResourceView(2, from.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(3, to.GetGPUVirtualAddress());
        l.Dispatch(groups, 1, 1);
    });
    gpu.read_buffer(&to, 0, 4 * out as u64).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
}

/// A packed buffer as the processor reads it, from what the console's format is: three corners a triangle.
fn unpacked(bytes: &[u8], count: u32, most: u32, turned: bool) -> Vec<u16> {
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let (blocks, described) = ((word(0) & 0x1ffff) as usize, word(4));
    let (list, numbers) = (12 + 16 * blocks, 12 + 16 * blocks + 4 * described as usize);
    (0..count)
        .flat_map(|t| {
            if t >= described {
                return [0; 3];
            }
            let w = word(list + 4 * t as usize);
            let block = (w >> 21) as usize;
            if block >= blocks {
                return [0; 3];
            }
            let record = 12 + 16 * block;
            let first = ((word(record) >> 14 & 1) << 16 | word(record + 4) & 0xffff) as usize;
            let mut c = [0, 7, 14].map(|shift| {
                let at = numbers + 2 * (first + (w >> shift & 0x7f) as usize);
                u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
            });
            if turned {
                c.swap(0, 2);
            }
            if c.iter().any(|&c| u32::from(c) >= most) { [0; 3] } else { c }
        })
        .collect()
}

#[test]
fn packed_triangles_come_out_as_they_were_put_in() {
    let Some((gpu, r)) = rays() else { return };
    let mut seed = 7;
    for (blocks, described, count, turned, shift) in [(3u32, 77u32, 77u32, false, 0usize), (9, 1001, 1001, true, 12), (2, 20, 31, false, 4), (300, 5000, 5000, false, 8), (0, 0, 5, true, 0)] {
        // Each block has places for 128 numbers; one of them lies past 65,536.
        let numbers = if blocks == 300 { 70_000 } else { 128 * blocks.max(1) };
        let mut bytes = vec![0u8; shift];
        let mut words = vec![blocks | 0xabc << 17, described, chance(&mut seed)];
        for b in 0..blocks {
            let first = if b == 299 { 66_000 } else { 128 * b };
            words.extend([(first >> 16) << 14 | 0x3fff, first & 0xffff | 0x7777 << 16, chance(&mut seed), chance(&mut seed)]);
        }
        for t in 0..described {
            // (One triangle names a block that is not there.)
            let block = if t == 3 { 2047 } else { chance(&mut seed) % blocks };
            words.push((0..3).fold(block << 21, |w, i| w | (chance(&mut seed) & 0x7f) << (7 * i)));
        }
        bytes.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        bytes.extend((0..numbers).flat_map(|_| ((chance(&mut seed) % 2000) as u16).to_le_bytes()));
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        let most = 1990;
        let want = unpacked(&bytes[shift..], count, most, turned);
        let out = 3 * count.div_ceil(2) as usize;
        let constants = [count, shift as u32, bytes.len() as u32, most, u32::from(turned)];
        let got: Vec<u16> = run(&gpu, &r, Program::Triangles, &bytes, &constants, count.div_ceil(128), out).iter().flat_map(|w| [*w as u16, (*w >> 16) as u16]).collect();
        assert!(got[..want.len()] == want, "{blocks} blocks, {described} triangles");
        // The bytes end early: nothing is read behind them, and what is missing is nothing.
        let end = (shift + 12 + 16 * blocks as usize + 4 * described as usize) as u32;
        let none = run(&gpu, &r, Program::Triangles, &bytes, &[count, shift as u32, end, most, 0], count.div_ceil(128), out);
        assert!(none.iter().all(|&w| w == 0));
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn small_corners_come_out_where_they_were() {
    let Some((gpu, r)) = rays() else { return };
    let mut seed = 11;
    for (order, stride, shift) in [(0u32, 8usize, 0usize), (1, 8, 4), (2, 12, 8), (77, 20, 12)] {
        let (begin, step) = ([-100.5f32, 20.25, 3.0], [1.0f32 / 1024.0, 0.5, 0.125]);
        let count = 150;
        let mut bytes = vec![0u8; shift];
        let head = [begin[0].to_bits(), begin[1].to_bits(), begin[2].to_bits(), order, step[0].to_bits(), step[1].to_bits(), step[2].to_bits(), 9];
        bytes.extend(head.iter().flat_map(|w| w.to_le_bytes()));
        let mut want = Vec::new();
        for _ in 0..count {
            let n = [chance(&mut seed) >> 8 & 0xff_ffff, chance(&mut seed) & 0xff_ffff, chance(&mut seed) & 0xffff];
            let at = bytes.len();
            bytes.extend((n[0] << 8 | n[1] & 0xff).to_le_bytes());
            bytes.extend((n[2] << 16 | n[1] >> 8).to_le_bytes());
            bytes.resize(at + stride, 0xcc);
            let p: [f32; 3] = std::array::from_fn(|i| n[i] as f32 * step[i] + begin[i]);
            want.extend(match order {
                0 => [p[2], p[1], p[0]],
                1 => [p[1], p[2], p[0]],
                _ => p,
            });
        }
        let got = run(&gpu, &r, Program::Corners, &bytes, &[count, shift as u32, bytes.len() as u32, stride as u32, 0], count.div_ceil(64), want.len());
        for (i, (got, want)) in got.iter().map(|&w| f32::from_bits(w)).zip(&want).enumerate() {
            assert!((got - want).abs() <= want.abs() * 1e-6, "number {i} of order {order}: {got} is not {want}");
        }
    }
    // What is no number, or nowhere near a world, is none, whole.
    let head = [0f32.to_bits(), f32::NAN.to_bits(), 0, 2, 1f32.to_bits(), 1f32.to_bits(), 1f32.to_bits(), 0];
    let bytes: Vec<u8> = head.iter().chain(&[0u32, 0]).flat_map(|w| w.to_le_bytes()).collect();
    let got = run(&gpu, &r, Program::Corners, &bytes, &[1, 0, bytes.len() as u32, 8, 0], 1, 3);
    assert!(got.iter().all(|&w| f32::from_bits(w).is_nan()), "{got:x?}");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A card that builds structures but traces from no ordinary program (DXR 1.0), and one with no ray tracing at all: the engine gets memory for the
/// structures it insists on, nothing is built, and there is an address for "no scene".
#[test]
fn a_card_without_rays_has_room_for_what_nobody_builds() {
    let Some(gpu) = Gpu::get() else { return };
    for tier in [0, D3D12_RAYTRACING_TIER_1_0.0] {
        let r = Rays::on_a_card(&gpu.device, &crate::render::mapper::Mapper::new(&gpu.device).unwrap(), tier, None).expect("the books of it");
        assert!(!r.on(), "tier {tier}");
        assert!(r.nothing % ALIGN == 0 && r.least > 0 && r.nothing != 0);
        let at = r.take(1000).unwrap();
        assert!(r.holds(at) && at != r.nothing && r.at(at) == Some((1000, None)));
        let all = [triangles([0, 6], [0, 3], 0, 0x1000, 12)];
        let sizes = r.sizes(&Inputs::new(BOTTOM, 0, 1, 0), &all);
        assert!(sizes[0] > 0 && (tier != 0 || sizes == [NOBODY; 3]), "tier {tier}: {sizes:?}");
        assert!(r.given_back(at, ""));
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn a_variable_goes_before_what_the_card_wants() {
    assert_eq!([Some("1"), Some(" 0 "), Some("x"), None].map(|v| (said(v, true), said(v, false))), [(true, true), (false, false), (true, false), (true, false)]);
}

/// Says on which thread it was freed; may be held up there.
struct Told(std::sync::mpsc::Sender<std::thread::ThreadId>, Option<std::sync::mpsc::Receiver<()>>);

impl Drop for Told {
    fn drop(&mut self) {
        if let Some(held) = self.1.take() {
            let _ = held.recv();
        }
        let _ = self.0.send(std::thread::current().id());
    }
}

/// A frame's end hands buffers over and goes on, even while another is being freed; what the queue has no room for is freed at once, and nothing is left
/// when it is all over.
#[test]
fn buffers_of_builds_are_freed_beside_the_frame() {
    let (say, freed) = std::sync::mpsc::channel();
    let (go, held) = std::sync::mpsc::channel();
    let me = std::thread::current().id();
    let drops = Drops::new(true);
    drops.release(vec![Told(say.clone(), Some(held))]);
    // (The first may still lie in the queue.)
    for _ in 0..DROPS_WAITING + 2 {
        drops.release(vec![Told(say.clone(), None)]);
    }
    let here = freed.try_iter().inspect(|by| assert_eq!(*by, me)).count();
    assert!((2..=3).contains(&here), "{here}");
    go.send(()).unwrap();
    drop(drops);
    let there = freed.try_iter().inspect(|by| assert_ne!(*by, me)).count();
    assert_eq!(here + there, DROPS_WAITING + 3);
}

/// What the builder is told of where there is nothing to build is the structures' own memory, and has in it what it should, for as long as they are there.
#[test]
fn what_stands_for_nothing_is_there_while_the_structures_are() {
    let Some((gpu, r)) = rays() else { return };
    let words = |r: &Rays| gpu.read_buffer(&r.point.resource, 0, size_of_val(&POINT) as u64).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
    // SAFETY: a plain question.
    assert_eq!(r.point.va, unsafe { r.point.resource.GetGPUVirtualAddress() });
    assert_eq!(words(&r), [0; 12]);
    (0..=2 * super::super::field::FRAMES).for_each(|_| r.frame());
    assert_eq!(words(&r), [0; 12]);
}

/// A ray for each of three places of each of 21 instances, which stand 8 apart: which instance it hit, and which of its geometries (a hundred numbers each,
/// from one on).
const EACH: &str = "
    RaytracingAccelerationStructure scene : register(t0);
    RWByteAddressBuffer o : register(u0);
    [RootSignature(\"SRV(t0), UAV(u0)\")] [numthreads(63, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        RayDesc ray;
        ray.Origin = float3(8 * (n / 3) + 2 * (n % 3) + 0.25, 0.25, -10);
        ray.Direction = float3(0, 0, 1);
        ray.TMin = 0;
        ray.TMax = 1000;
        RayQuery<RAY_FLAG_FORCE_OPAQUE | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES> q;
        q.TraceRayInline(scene, 0, 0xff, ray);
        q.Proceed();
        o.Store(4 * n, q.CommittedStatus() == COMMITTED_TRIANGLE_HIT ? 1 + 100 * q.CommittedInstanceIndex() + q.CommittedGeometryIndex() : 0);
    }";

/// In how many of so many worlds somebody is lost, or hit where he is not, and the first of them. A world: up to 21 instances of 2 to 5 structures in any
/// order; each of full geometries, of full and empty ones in any order, or of empty ones alone (triangles or boxes), near its own origin or far from it. Every
/// full geometry has a ray of its own. `none`: what stands for an empty triangle and an empty box, given where [`POINT`] is and where a triangle and a box
/// are that no ray comes near. (Every world's structures lie where those of the one before lay, as the engine's do. They are the same worlds each time.)
fn worlds_that_lose(gpu: &Gpu, many: u32, none: impl Fn(u64, [u64; 2]) -> [D3D12_RAYTRACING_GEOMETRY_DESC; 2]) -> Option<(usize, Option<String>)> {
    const FAR: [f32; 4] = [0.0, 64.0, 4096.0, -4096.0];
    let code = crate::render::pipelines::tests::compiled("cs_6_5", EACH)?;
    let (device, looks): (ID3D12Device5, _) = (gpu.device.cast().unwrap(), Looks::new(gpu, &code));
    let input = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 1 << 13, D3D12_RESOURCE_FLAG_NONE);
    let floats = |at: u64, all: &[f32]| gpu.write_buffer(&input, at, &all.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>());
    gpu.write_buffer(&input, 0, &POINT.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    floats(0x40, &[0.0, 1000.0, 0.0, 1.0, 1000.0, 0.0, 0.0, 1001.0, 0.0]);
    floats(0x80, &[0.0, 1000.0, 0.0, 1.0, 1001.0, 1.0]);
    for (n, far) in FAR.iter().enumerate() {
        for slot in 0..3u8 {
            let (x, z) = (far + 2.0 * f32::from(slot), 5.0 + f32::from(slot));
            floats(0x100 + 0x40 * (3 * n as u64 + u64::from(slot)), &[x, 0.0, z, x + 1.0, 0.0, z, x, 1.0, z]);
        }
    }
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut any = |most: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % most as u64) as usize
    };
    let (memory, notes) = (structure_buffer(&gpu.device, 1 << 20).unwrap(), own_buffer(&gpu.device, 1 << 20).unwrap());
    // SAFETY: plain questions.
    let [at, base, scratch] = [&input, &memory, &notes].map(|b| unsafe { b.GetGPUVirtualAddress() });
    let nones = none(at, [at + 0x40, at + 0x80]);
    let (mut lose, mut first) = (0, None);
    for world in 0..many {
        // Each structure: its geometries, where each of its three rays hits, and how far it is from its origin.
        let structures: Vec<(Vec<_>, [Option<usize>; 3], usize)> = (0..2 + any(4))
            .map(|_| {
                let (kind, far, begins) = (any(4), any(4), any(3));
                let mut parts: Vec<Option<usize>> = if kind < 2 { (0..1 + any(3)).map(|k| Some((begins + k) % 3)).collect() } else { vec![] };
                (0..if kind == 0 { 0 } else { 1 + any(5) }).for_each(|_| parts.insert(any(parts.len() + 1), None));
                let full = |slot: usize| triangles([0, FLOATS_3], [0, 3], 0, 0x20, 12).for_builder([0, 0, at + 0x100 + 0x40 * (3 * far + slot) as u64], 0);
                (parts.iter().map(|p| p.map_or(nones[usize::from(kind == 3)], full)).collect(), std::array::from_fn(|slot| parts.iter().position(|p| *p == Some(slot))), far)
            })
            .collect();
        let (mut end, mut places) = (base, Vec::new());
        for (all, ..) in &structures {
            places.push(end);
            end += ask(&device, &inputs(BOTTOM, FAST_TRACE, all.len() as u32, 0, all))[0];
        }
        let instances: Vec<usize> = (0..1 + any(21)).map(|_| any(structures.len())).collect();
        let words = instances.iter().enumerate().flat_map(|(n, &of)| {
            let rows = [1.0, 0.0, 0.0, 8.0 * n as f32 - FAR[structures[of].2], 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
            rows.into_iter().chain([0xff << 24, 0, places[of] as u32, (places[of] >> 32) as u32])
        });
        gpu.write_buffer(&input, 0x1000, &words.flat_map(u32::to_le_bytes).collect::<Vec<_>>());
        gpu.run(|l| {
            let of_all = structures.iter().zip(&places).map(|((all, ..), to)| (*to, inputs(BOTTOM, FAST_TRACE, all.len() as u32, 0, all)));
            for (to, inputs) in of_all.chain([(end, inputs(TOP, FAST_TRACE, instances.len() as u32, at + 0x1000, &[]))]) {
                let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC { DestAccelerationStructureData: to, Inputs: inputs, SourceAccelerationStructureData: 0, ScratchAccelerationStructureData: scratch };
                // SAFETY: a list of the test's own, run to its end before anything it names goes; places inside our buffers.
                unsafe { l.BuildRaytracingAccelerationStructure(&desc, None) };
                barrier(l);
            }
            looks.at(l, end);
        });
        let seen: Vec<u32> = gpu.read_buffer(&looks.2, 0, 4 * 63).chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        let want: Vec<u32> = (0..63).map(|n| instances.get(n / 3).and_then(|&of| structures[of].1[n % 3]).map_or(0, |g| 1 + (100 * (n / 3) + g) as u32)).collect();
        if seen != want {
            lose += 1;
            first.get_or_insert_with(|| format!("world {world}, {instances:?} of {:?}: {seen:?}, not {want:?}", structures.iter().map(|s| s.1).collect::<Vec<_>>()));
        }
    }
    Some((lose, first))
}

fn as_points(at: u64, _: [u64; 2]) -> [D3D12_RAYTRACING_GEOMETRY_DESC; 2] {
    [triangles([0, FLOATS_3], [0, 0], 0, 0x20, 12), Geometry([1 | 1 << 32, 0, 0x40, 24, 0, 0, 0])].map(|g| g.for_builder([0; 3], at))
}

/// What stands for nothing takes nobody away, however many instances there are and in whatever order.
#[test]
fn nobody_is_lost_in_worlds_of_many_instances_on_the_card() {
    let Some(gpu) = Gpu::get().filter(|gpu| crate::render::card::rays_of(&gpu.device) >= D3D12_RAYTRACING_TIER_1_1.0) else { return };
    let Some(lose) = worlds_that_lose(&gpu, 600, as_points) else { return };
    assert_eq!(lose, (0, None));
}

/// The same on Windows' software card, which loses somebody in one or two of a hundred such worlds whatever is in them: so it is counted beside the same
/// worlds with real geometries, that no ray comes near, in place of the empty ones. (With triangles whose x is no number it is some 35 of a hundred.)
#[test]
fn nobody_is_lost_in_worlds_of_many_instances_on_the_software_card() {
    let gpu = Gpu::software();
    let real = |_: u64, [triangle, a_box]: [u64; 2]| [triangles([0, FLOATS_3], [0, 3], 0, 0x20, 12).for_builder([0, 0, triangle], 0), Geometry([1 | 1 << 32, 1, 0x40, 24, 0, 0, 0]).for_builder([0, 0, a_box], 0)];
    let (Some((lose, first)), Some((with_real, _))) = (worlds_that_lose(&gpu, 600, as_points), worlds_that_lose(&gpu, 600, real)) else { return };
    println!("{lose} of 600 worlds lose somebody, {with_real} with nothing empty in them");
    assert!(lose <= 2 * with_real + 20, "{lose} of 600 worlds lose somebody, {with_real} with nothing empty in them: {first:?}");
}
