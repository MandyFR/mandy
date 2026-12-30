//! The memory of structures and its books, sizes, and the programs that unpack geometry against what a processor makes of the same bytes.
//! (Builds and what rays hit: `structures_tests.rs`.)
use super::*;
use crate::render::testgpu::{Gpu, committed};

fn rays() -> Option<(Gpu, Rays)> {
    let gpu = Gpu::get()?;
    let rays = Rays::new(&gpu.device, &crate::render::mapper::Mapper::new(&gpu.device).unwrap()).expect("structures for rays");
    Some((gpu, rays))
}

/// Whether the switch is left alone. (The whole set runs once with the card's own way on as well: how it is without is of no concern there.)
pub(in crate::render) fn nobody_asked() -> bool {
    std::env::var_os(PLACES).is_none()
}

/// No card keeps the list of places itself unless somebody asks for it: Intel's as little as others.
#[test]
fn the_switch_alone_has_the_card_keep_the_list() {
    use crate::render::card::{Intel, TEST_INTEL};
    let Some(gpu) = Gpu::get().filter(|_| nobody_asked()) else { return };
    for card in [None, Some(Intel::Other)] {
        TEST_INTEL.set(card);
        let rays = Rays::new(&gpu.device, &crate::render::mapper::Mapper::new(&gpu.device).unwrap());
        TEST_INTEL.set(None);
        assert!(!rays.expect("structures for rays").card_keeps());
    }
}

/// The same where the card keeps the list of places itself.
fn kept_by_the_card() -> Option<(Gpu, Rays)> {
    let gpu = Gpu::get()?;
    let mapper = crate::render::mapper::Mapper::new(&gpu.device).unwrap();
    let rays = Rays::on_a_card(&gpu.device, &mapper, crate::render::card::rays_of(&gpu.device), None, true).expect("structures for rays");
    assert!(rays.card_keeps());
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
    let (signature, programs) = programs(&gpu.device, false).unwrap();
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
                    super::starts(l, &constants, [at + 0x400, table.GetGPUVirtualAddress()], [&pool, &copy, &left].map(|b| b.GetGPUVirtualAddress()), count.div_ceil(64)).unwrap();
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

/// The card's list of places, and what the card finds in it for an instance: the copy the builder gets names its structure or the empty one, and where in the pool it
/// is said that its triangles are. Nothing is built here.
struct Card<'a>(&'a Gpu, &'a Rays);

impl Card<'_> {
    /// The card comes to a list that says this.
    fn runs(&self, says: &[Entry]) {
        if says.is_empty() {
            return;
        }
        let from = committed(&self.0.device, D3D12_HEAP_TYPE_DEFAULT, 12 * says.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        self.0.write_buffer(&from, 0, &says.iter().flatten().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        // SAFETY: a list of the test's own, run to its end before its buffer goes.
        self.0.run(|l| unsafe { self.1.say(l, from.GetGPUVirtualAddress(), says.len() as u32).unwrap() });
    }

    /// Whether an instance of the structure at `at` names it in the copy, and what is said of its triangles.
    fn finds(&self, at: u64) -> (bool, u32) {
        let mut words = [0u32; 16];
        [words[0], words[5], words[10]] = [1f32.to_bits(); 3];
        [words[14], words[15]] = [at as u32, (at >> 32) as u32];
        let gpu = self.0;
        let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 64, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&from, 0, &words.map(u32::to_le_bytes).concat());
        let [answers, copy] = [256, 256].map(|bytes| own_buffer(&gpu.device, bytes).unwrap());
        let (table, [low, high, entries]) = self.1.places();
        let (left, nobody) = self.1.left_at();
        let constants = [1, 0, 0, low, high, entries, nobody as u32, (nobody >> 32) as u32];
        // SAFETY: buffers of the test's; a program of ours, with its parameters.
        gpu.run(|l| unsafe {
            l.SetComputeRootSignature(&self.1.signature);
            l.SetPipelineState(self.1.program(Program::Instances));
            super::starts(l, &constants, [from.GetGPUVirtualAddress(), table], [answers.GetGPUVirtualAddress(), copy.GetGPUVirtualAddress(), left], 1).unwrap();
        });
        let read = |b: &ID3D12Resource, at: usize| u32::from_le_bytes(gpu.read_buffer(b, at as u64, 4)[..4].try_into().unwrap());
        let named = u64::from(read(&copy, 56)) | u64::from(read(&copy, 60)) << 32;
        assert!(named == nobody || named == at, "{named:#x} for {at:#x}");
        (named == at, read(&answers, 0))
    }
}

const NONE: (bool, u32) = (false, NOWHERE);

/// The books and the list of places as the processor keeps it, unless the switch is on: it says at once what is recorded, and nothing goes to the card for it.
#[test]
fn what_is_kept_beside_a_structure_follows_it() {
    let Some((_gpu, r)) = rays().filter(|_| nobody_asked()) else { return };
    let Places::Processor(places) = &r.places else { panic!("a card of nobody's in particular") };
    // SAFETY: the mapping of the test's own.
    let place = |at: u64| unsafe { ((places.cpu + ((at - r.structures.va) / ALIGN * 4) as usize) as *const u32).read() };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let (a, b) = (r.take(4096).unwrap(), r.take(4096).unwrap());
    let kept = &mut Vec::new();
    let mut built = |at: u64, beside: u64, varies: bool| r.built(at, is, beside, varies, kept);
    assert_eq!((place(a), r.beside(a)), (NOWHERE, None));
    let first = built(a, 5000, false);
    assert!(first != 0 && first != NOWHERE);
    assert_eq!((place(a), r.beside(a)), (first, Some(first.into())));
    assert_eq!(built(a, 4900, false), first, "the same place as long as it serves");
    let more = built(a, 6000, false);
    assert_ne!(more, first);
    let mut said = Vec::new();
    r.made_small(a, b, &mut said);
    assert_eq!((place(b), r.beside(b), r.beside(a), r.at(b)), (more, Some(more.into()), None, Some((4096, Some(Built { small: true, ..is })))));
    // Built, with nothing kept: the list says so, for those who only ask whether there is a structure. Given back, it says there is none.
    let unkept = NOWHERE - 1;
    assert_eq!((built(b, 0, false), place(b)), (NOWHERE, unkept));
    // One of instances in the place of one of geometry nobody told us the end of, and the other way round: what is there now counts.
    assert_eq!((built(b, 0, true), place(b)), (NOWHERE, NOWHERE));
    assert_eq!((built(b, 0, false), place(b)), (NOWHERE, unkept));
    // A structure of instances has its bytes beside it, and is none an instance may name.
    let top = r.take(4096).unwrap();
    assert!(built(top, 100, true) != NOWHERE && r.beside(top).is_some());
    assert_eq!(place(top), NOWHERE);
    // (Not before the card is through with the frames that name it.)
    r.given_back(b, "");
    for _ in 1..super::super::field::FRAMES {
        r.frame();
        assert_eq!(place(b), unkept, "a list of instances on its way still finds it");
    }
    r.frame();
    assert_eq!(place(b), NOWHERE);
    // Pieces of the engine's stretch are dealt out again when it likes. One built at the same place meanwhile stays; one that lies over another
    // ends it at once.
    let stretch = r.take_stretch(1 << 20).unwrap();
    assert!(r.piece(stretch, 1024));
    built(stretch, 0, false);
    r.given_back(stretch, "");
    assert!(r.piece(stretch, 1024));
    assert_eq!(place(stretch), unkept);
    built(stretch, 0, false);
    (0..=super::super::field::FRAMES).for_each(|_| {
        assert!(!r.goes(), "nothing for the card");
        r.frame();
    });
    assert_eq!(place(stretch), unkept, "the new one's");
    r.piece(stretch + 1024, 1024);
    built(stretch + 1024, 0, false);
    r.given_back(stretch + 1024, "");
    assert!(r.piece(stretch + 1536, 1024));
    assert_eq!((place(stretch), place(stretch + 1024)), (unkept, NOWHERE));
    assert_eq!(built(0x1230_0000, 100, false), NOWHERE, "memory of somebody else");
    assert!(kept.is_empty() && said.is_empty() && r.programs.len() == Program::Places as usize, "the card has nothing to write, nor what to write it with");
}

/// While a list is recorded that builds a structure, the card may still be at one of a frame before that names it already: the world comes in. What lies at its
/// address then is no structure, and the card's builder may never come back from it. So it is one from the moment the card has built it, not before.
#[test]
fn a_structure_is_there_once_the_card_has_built_it() {
    let Some((gpu, r)) = kept_by_the_card() else { return };
    let card = Card(&gpu, &r);
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let (a, b) = (r.take(4096).unwrap(), r.take(4096).unwrap());
    assert_eq!((card.finds(a), card.finds(b)), (NONE, NONE));
    let mut says = Vec::new();
    let first = r.built(a, is, 5000, false, &mut says);
    assert!(first != 0 && first != NOWHERE && r.at(a) == Some((4096, Some(is))) && r.beside(a) == Some(first.into()));
    assert_eq!(card.finds(a), NONE, "recorded, and the card has not come to it");
    card.runs(&says);
    assert_eq!(card.finds(a), (true, first));

    // Built once more at the same place, with more beside it: what is there stays what it is until the card has built the new one.
    says.clear();
    let more = r.built(a, is, 6000, false, &mut says);
    assert_ne!(more, first);
    assert_eq!(card.finds(a), (true, first), "the one before is still whole");
    card.runs(&says);
    assert_eq!(card.finds(a), (true, more));
    assert_eq!(r.built(a, is, 5900, false, &mut says), more, "the same place as long as it serves");

    // Made smaller: the copy is there once the card has made it, and the first one stays for lists on their way.
    says.clear();
    r.made_small(a, b, &mut says);
    assert_eq!((r.beside(b), r.beside(a), r.at(b)), (Some(more.into()), None, Some((4096, Some(Built { small: true, ..is })))));
    assert_eq!((card.finds(a), card.finds(b)), ((true, more), NONE));
    card.runs(&says);
    assert_eq!((card.finds(a), card.finds(b)), ((true, more), (true, more)));

    // Built with nothing kept beside it: there, but nobody finds triangles. One of instances is none that an instance may name.
    says.clear();
    assert_eq!(r.built(b, is, 0, false, &mut says), NOWHERE);
    let top = r.take(4096).unwrap();
    assert!(r.built(top, is, 100, true, &mut says) != NOWHERE && r.beside(top).is_some());
    card.runs(&says);
    assert_eq!((card.finds(b), card.finds(top)), ((true, NOWHERE), NONE));
    // One of instances in the place of one of geometry nobody told us the end of, and the other way round: what is there now counts.
    for (varies, there) in [(true, NONE), (false, (true, NOWHERE))] {
        says.clear();
        r.built(b, is, 0, varies, &mut says);
        card.runs(&says);
        assert_eq!(card.finds(b), there, "instances: {varies}");
    }
    assert_eq!(r.built(0x1230_0000, is, 100, false, &mut says), NOWHERE, "memory of somebody else");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Given back, a structure stays for lists on their way, and is struck out by one behind them all, well before its address is anybody's again.
#[test]
fn a_structure_given_back_is_struck_out_behind_the_lists_that_name_it() {
    let Some((gpu, r)) = kept_by_the_card() else { return };
    let card = Card(&gpu, &r);
    let is = Built { flags: 0, sum: 7, small: false };
    let mut says = Vec::new();
    let a = r.take(4096).unwrap();
    r.built(a, is, 500, false, &mut says);
    card.runs(&says);
    r.given_back(a, "");
    // (A list that was open on another thread when it was given back may be three frames on its way.)
    for frame in 1..4 {
        r.frame();
        assert_eq!((r.goes(), r.gone(), card.finds(a).0), (false, vec![], true), "{frame} frames later a list that names it may still be on its way");
    }
    r.frame();
    assert!(r.goes() && r.goes(), "asked, and still to be said");
    let gone = r.gone();
    assert_eq!((gone.len(), r.goes(), r.gone().len(), card.finds(a).0), (1, false, 0, true), "said once, and true once the card comes to it");
    card.runs(&gone);
    assert_eq!(card.finds(a), NONE);
    // Dealt again: there is nothing at it before its own build.
    (0..super::super::field::FRAMES).for_each(|_| r.frame());
    assert_eq!((r.take(4096), card.finds(a)), (Some(a), NONE), "the first place that fits");
    says.clear();
    let place = r.built(a, is, 500, false, &mut says);
    assert_eq!(card.finds(a), NONE);
    card.runs(&says);
    assert_eq!(card.finds(a), (true, place));

    // Pieces of the engine's stretch are dealt out again when it likes. What is at the same beginning stays whole until the next one is built there.
    let stretch = r.take_stretch(1 << 20).unwrap();
    let build = |at: u64| {
        let mut says = Vec::new();
        assert!(r.piece(at, 1024));
        let place = r.built(at, is, 300, false, &mut says);
        (says, place)
    };
    let (says, old) = build(stretch);
    card.runs(&says);
    r.given_back(stretch, "");
    let (says, new) = build(stretch);
    (0..GOES).for_each(|_| r.frame());
    // (Somebody has the address, and the card has not come to what is built there. The old one goes by its own word: the new one is there whichever list runs first.)
    let gone = r.gone();
    assert_eq!((gone.len(), card.finds(stretch)), (1, (true, old)));
    card.runs(&says);
    card.runs(&gone);
    assert_eq!(card.finds(stretch), (true, new));
    // One that lies over another ends it, when it is built and not before.
    let (says, other) = build(stretch + 1024);
    card.runs(&says);
    r.given_back(stretch + 1024, "");
    let (says, over) = build(stretch + 768);
    assert_eq!((card.finds(stretch + 1024), card.finds(stretch + 768)), ((true, other), NONE));
    card.runs(&says);
    assert_eq!((card.finds(stretch + 1024), card.finds(stretch + 768)), (NONE, (true, over)));
    // One that was dealt over another and never built takes both along.
    let (says, _) = build(stretch + 4096);
    card.runs(&says);
    r.given_back(stretch + 4096, "");
    assert!(r.piece(stretch + 3840, 1024));
    r.given_back(stretch + 3840, "");
    (0..GOES).for_each(|_| r.frame());
    card.runs(&r.gone());
    assert_eq!(card.finds(stretch + 4096), NONE);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A structure is given back and smaller ones are dealt in its place: one where it began and one behind that. What is left of the old one ends with whichever is
/// built first; the word at its beginning is its successor's from then on, and nobody else takes it away. In every order, in one batch and in two.
#[test]
fn two_pieces_in_the_place_of_one_leave_each_other_alone() {
    let Some((gpu, r)) = kept_by_the_card() else { return };
    let card = Card(&gpu, &r);
    let is = Built { flags: 0, sum: 7, small: false };
    let stretch = r.take_stretch(1 << 20).unwrap();
    let small = r.take(4096).unwrap();
    for way in 0..16u64 {
        let (behind_first, built_behind_first, at_once, copied) = (way & 1 != 0, way & 2 != 0, way & 4 != 0, way & 8 != 0);
        let what = format!("dealt {} first, built {} first, {}, {}", if behind_first { "behind" } else { "front" }, if built_behind_first { "behind" } else { "front" }, if at_once { "in one batch" } else { "in two" }, if copied { "the front one a smaller copy" } else { "both built" });
        let front = stretch + way * 8192;
        let behind = front + 1024;
        let mut says = Vec::new();
        assert!(r.piece(front, 2048));
        let old = r.built(front, is, 300, false, &mut says);
        r.built(small, is, 200, false, &mut says);
        card.runs(&says);
        r.given_back(front, "");
        let pieces = if behind_first { [behind, front] } else { [front, behind] };
        assert!(pieces.iter().all(|&at| r.piece(at, 1024)));
        assert_eq!(card.finds(front), (true, old), "{what}: whole until something is built over it");
        let build = |at: u64, says: &mut Vec<Entry>| match (at == front, copied) {
            (true, true) => r.made_small(small, front, says),
            _ => _ = r.built(at, is, 100, false, says),
        };
        let order = if built_behind_first { [behind, front] } else { [front, behind] };
        let mut says = Vec::new();
        for (n, at) in order.into_iter().enumerate() {
            build(at, &mut says);
            if !at_once {
                card.runs(&std::mem::take(&mut says));
                assert!(card.finds(at).0, "{what}: the one that is built now");
                assert_eq!(card.finds(front).0, at == front || n == 1, "{what}: after {} the word in front is of a structure that is whole, or none", n + 1);
            }
        }
        card.runs(&in_no_order(says));
        let places = [front, behind].map(|at| (true, r.beside(at).unwrap() as u32));
        assert_eq!([front, behind].map(|at| card.finds(at)), places, "{what}: both are there");
        // And they stay: nothing of the old one is left to be said.
        (0..=GOES).for_each(|_| r.frame());
        card.runs(&r.gone());
        assert_eq!([front, behind].map(|at| card.finds(at).0), [true; 2], "{what}: some frames later");
    }
    // The one in front is built and given back before the one behind is built: lists on their way still find it.
    let front = stretch + 16 * 8192;
    let mut says = Vec::new();
    assert!(r.piece(front, 2048));
    r.built(front, is, 300, false, &mut says);
    r.given_back(front, "");
    assert!(r.piece(front, 1024) && r.piece(front + 1024, 1024));
    let place = r.built(front, is, 100, false, &mut says);
    r.given_back(front, "");
    r.built(front + 1024, is, 100, false, &mut says);
    card.runs(&in_no_order(says));
    assert_eq!(card.finds(front), (true, place));

    // Two lie over the rest of an old one, and none where it began: it ends with whichever is built, the first dealt or the second. If neither is, it goes as
    // others do.
    for (way, first) in [(0, Some(1024)), (1, Some(2048)), (2, None)] {
        let old = stretch + (17 + way) * 8192;
        let mut says = Vec::new();
        assert!(r.piece(old, 3072));
        r.built(old, is, 300, false, &mut says);
        card.runs(&says);
        r.given_back(old, "");
        assert!(r.piece(old + 1024, 1024) && r.piece(old + 2048, 1024));
        assert!(card.finds(old).0, "{first:?}: nothing is built over it yet");
        if let Some(first) = first {
            says.clear();
            r.built(old + first, is, 100, false, &mut says);
            card.runs(&says);
        } else {
            (0..GOES).for_each(|_| r.frame());
            card.runs(&r.gone());
        }
        assert_eq!(card.finds(old), NONE, "{first:?}");
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// What a batch says goes out at once, in no order: an entry has one word there, or is only taken away from.
#[test]
fn what_is_said_at_once_needs_no_order() {
    // (Entry, word, and the old one it takes that of.)
    assert_eq!(in_no_order(vec![[1, 10, NOWHERE], [2, 20, NOWHERE], [1, 11, NOWHERE]]), [[1, 11, NOWHERE], [2, 20, NOWHERE]], "the last word");
    assert_eq!(in_no_order(vec![[1, NOWHERE, 5], [1, 10, NOWHERE]]), [[1, 10, NOWHERE]], "said anew behind that");
    assert_eq!(in_no_order(vec![[1, 10, NOWHERE], [1, NOWHERE, 5]]), [[1, 10, NOWHERE]], "it says something else by then");
    assert_eq!(in_no_order(vec![[1, 10, NOWHERE], [1, NOWHERE, 10]]), [[1, NOWHERE, NOWHERE]], "taken away in the same batch");
    assert_eq!(in_no_order(vec![[1, NOWHERE, 5], [1, NOWHERE, 6], [1, NOWHERE, 5]]), [[1, NOWHERE, 5], [1, NOWHERE, 6]], "either of two old ones");
}

/// The card takes away only what it is told by its word: a newer one that is there by then stays, whichever of two lists runs first.
#[test]
fn a_word_is_taken_away_only_if_it_is_the_old_one() {
    let Some((gpu, r)) = kept_by_the_card() else { return };
    let card = Card(&gpu, &r);
    let is = Built { flags: 0, sum: 7, small: false };
    let stretch = r.take_stretch(1 << 20).unwrap();
    for behind_first in [false, true] {
        let front = stretch + u64::from(behind_first) * 8192;
        let mut says = Vec::new();
        assert!(r.piece(front, 2048));
        r.built(front, is, 300, false, &mut says);
        card.runs(&in_no_order(says));
        r.given_back(front, "");
        // Recorded in this order, in two lists: one built where the old one began, one over its rest.
        let (mut one, mut two) = (Vec::new(), Vec::new());
        assert!(r.piece(front, 1024));
        let place = r.built(front, is, 100, false, &mut one);
        assert!(r.piece(front + 1024, 1024));
        r.built(front + 1024, is, 100, false, &mut two);
        if behind_first {
            card.runs(&in_no_order(two));
            assert_eq!(card.finds(front), NONE, "the old one is built over, and the new one not built yet");
            card.runs(&in_no_order(one));
        } else {
            card.runs(&in_no_order(one));
            card.runs(&in_no_order(two));
        }
        assert_eq!(card.finds(front), (true, place), "the one behind first: {behind_first}");
        assert!(card.finds(front + 1024).0);
    }
    // One the engine deals again without a word: what lay under the rest of the first ends with the second as well.
    let at = stretch + 3 * 8192;
    let mut says = Vec::new();
    assert!(r.piece(at + 1024, 1024));
    r.built(at + 1024, is, 100, false, &mut says);
    card.runs(&in_no_order(std::mem::take(&mut says)));
    r.given_back(at + 1024, "");
    assert!(r.piece(at, 2048) && r.piece(at, 2048));
    r.built(at, is, 100, false, &mut says);
    card.runs(&in_no_order(says));
    assert_eq!((card.finds(at).0, card.finds(at + 1024)), (true, NONE));
    // A smaller copy goes on with what was kept beside the first one. The copy goes first, and what was kept with it: by the time the first one goes, the next one at
    // its place may get the very same piece of the pool. It is another structure all the same.
    let (x, z) = (stretch + 4 * 8192, stretch + 5 * 8192);
    let mut says = Vec::new();
    assert!(r.piece(x, 1024) && r.piece(z, 1024));
    let kept = r.built(x, is, 50_000, false, &mut says);
    r.made_small(x, z, &mut says);
    card.runs(&in_no_order(std::mem::take(&mut says)));
    r.given_back(z, "");
    (0..super::super::field::FRAMES).for_each(|_| {
        card.runs(&in_no_order(r.gone()));
        r.frame();
    });
    r.given_back(x, "");
    assert!(r.piece(x, 1024));
    assert_eq!(r.built(x, is, 50_000, false, &mut says), kept, "the same piece of the pool");
    card.runs(&in_no_order(says));
    (0..GOES).for_each(|_| {
        r.frame();
        card.runs(&in_no_order(r.gone()));
    });
    assert_eq!(card.finds(x), (true, kept));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The list that takes an old one's word away waits on its queue, for as long as one may. What is built over the old one meanwhile, for another queue, runs first
/// and takes the word away itself: nobody finds the old one in memory that is another's.
#[test]
fn what_is_built_over_an_old_one_does_not_count_on_a_list_that_waits() {
    let Some((gpu, r)) = kept_by_the_card() else { return };
    let card = Card(&gpu, &r);
    let is = Built { flags: 0, sum: 7, small: false };
    let stretch = r.take_stretch(1 << 20).unwrap();
    let build = |at: u64, len: u64| {
        let mut says = Vec::new();
        assert!(r.piece(at, len));
        r.built(at, is, 0, false, &mut says);
        in_no_order(says)
    };
    let mut there = Vec::new();
    for later in 0..=OPEN {
        let at = stretch + later * 4096;
        card.runs(&build(at, 2048));
        r.given_back(at, "");
        (0..GOES).for_each(|_| r.frame());
        let waits = in_no_order(r.gone());
        assert_eq!(waits.len(), 1);
        (0..later).for_each(|_| r.frame());
        card.runs(&build(at + 1024, 1024));
        if card.finds(at) != NONE {
            there.push(later);
        }
        card.runs(&waits);
        assert_eq!((card.finds(at), card.finds(at + 1024).0), (NONE, true));
    }
    assert_eq!(there, [], "frames after the list that waits was recorded");
}

/// Many frames go by without a list to say it in: what was given back is still to be said then.
#[test]
fn what_nobody_told_the_card_is_not_forgotten() {
    let Some((_gpu, r)) = kept_by_the_card() else { return };
    let a = r.take(4096).unwrap();
    r.built(a, Built { flags: 0, sum: 7, small: false }, 500, false, &mut Vec::new());
    r.given_back(a, "");
    (0..4 * super::super::field::FRAMES).for_each(|_| r.frame());
    assert!(r.goes(), "still to be said");
    assert_eq!((r.gone().len(), r.goes()), (1, false));
}

/// One is built over the rest of an old one, so many frames after that was given back, in a list that stays open for up to three frames more. Meanwhile the next one
/// is built where the old one began, in a list that runs first: it is there, also once the late list has taken the old one's word away. (The random orders below do not
/// come to this: here they are all gone through.)
#[test]
fn a_list_that_comes_late_takes_no_newer_word_away() {
    let Some((gpu, r)) = kept_by_the_card() else { return };
    let card = Card(&gpu, &r);
    let is = Built { flags: 0, sum: 7, small: false };
    let stretch = r.take_stretch(1 << 20).unwrap();
    let build = |at: u64, len: u64| {
        let mut says = Vec::new();
        assert!(r.piece(at, len));
        r.built(at, is, 0, false, &mut says);
        in_no_order(says)
    };
    let frame = || {
        r.frame();
        card.runs(&in_no_order(r.gone()));
    };
    let mut lost = Vec::new();
    for (n, (after, open)) in (0..3 * super::super::field::FRAMES).flat_map(|after| (0..=OPEN).map(move |open| (after, open))).enumerate() {
        let at = stretch + n as u64 * 4096;
        card.runs(&build(at, 2048));
        r.given_back(at, "");
        (0..after).for_each(|_| frame());
        let late = build(at + 1024, 1024);
        (0..open).for_each(|_| frame());
        card.runs(&build(at, 1024));
        card.runs(&late);
        if !card.finds(at).0 || !card.finds(at + 1024).0 {
            lost.push((after, open));
        }
    }
    assert_eq!(lost, [], "frames until the late list was begun, and for how many it was open");
    // Nothing is kept in mind for ever.
    (0..3 * super::super::field::FRAMES).for_each(|_| frame());
    assert_eq!(r.fading().len(), 0);
}

/// Pieces are dealt, built, built again, made smaller, given back and dealt again without a word, in any order the engine may have; and the card runs what was
/// recorded in any order in which nothing overtakes what touches the same memory. Beside the books goes a model of that memory: what was built last in every 256
/// bytes of it. After each list that runs the list of places is true: a structure that is there and not built over is found; whatever is found is whole; and one
/// that was given back stays for lists on their way, as long as nothing is built over it.
#[test]
fn whatever_the_order_the_list_of_places_is_true() {
    const UNITS: usize = 48;
    let Some((_gpu, r)) = kept_by_the_card() else { return };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    // (Which piece, how long, and which structure is in it.)
    #[derive(Clone, Copy, Debug)]
    struct Piece {
        at: usize,
        len: usize,
        built: Option<usize>,
    }
    /// A list that was recorded and has not run: in which frame, what it writes and reads, and what it says.
    struct List {
        frame: u32,
        touches: Vec<(usize, usize)>,
        builds: Option<usize>,
        says: Vec<Entry>,
    }
    struct Structure {
        at: usize,
        len: usize,
        back: Option<u32>,
        ran: bool,
    }
    let mut run = 0;
    for seed in 0..300u64 {
        let mut seed = seed * 7919 + 1;
        let mut dice = |n: usize| chance(&mut seed) as usize / 7 % n;
        let stretch = r.take_stretch(UNITS as u64 * ALIGN).unwrap();
        let place = |unit: usize| stretch + unit as u64 * ALIGN;
        let base = entry(stretch - r.structures.va) as usize;
        let mut live: Vec<Piece> = Vec::new();
        let mut all: Vec<Structure> = Vec::new();
        let mut lists: Vec<List> = Vec::new();
        let (mut memory, mut words) = ([usize::MAX; UNITS], [(NOWHERE, usize::MAX); UNITS]);
        let (mut frame, mut past) = (0, Vec::new());
        for _ in 0..600 {
            match dice(14) {
                0..=3 => {
                    let (at, len) = (dice(UNITS), 1 + dice(6));
                    let end = at + len;
                    let on: Vec<usize> = (0..live.len()).filter(|&i| live[i].at < end && at < live[i].at + live[i].len).collect();
                    // (Free, or the same beginning again: nobody told us the end of that one.)
                    let again = on.len() == 1 && live[on[0]].at == at;
                    if end <= UNITS && (on.is_empty() || again) {
                        if again {
                            let old = live.swap_remove(on[0]);
                            old.built.inspect(|&n| all[n].back = Some(frame));
                        }
                        past.push(format!("deal {at}+{len}{}", if again { " again" } else { "" }));
                        assert!(r.piece(place(at), len as u64 * ALIGN));
                        live.push(Piece { at, len, built: None });
                    }
                }
                4..=7 if !live.is_empty() => {
                    let i = dice(live.len());
                    let Piece { at, len, built } = live[i];
                    // Made smaller: a copy of another that is built.
                    let from = live.iter().find(|p| p.built.is_some() && p.at != at && p.len >= len && r.beside(place(p.at)).is_some()).copied();
                    let (mut says, mut touches) = (Vec::new(), vec![(at, at + len)]);
                    match from {
                        Some(from) if built.is_none() && dice(3) == 0 => {
                            past.push(format!("copy {} to {at}", from.at));
                            touches.push((from.at, from.at + from.len));
                            r.made_small(place(from.at), place(at), &mut says);
                        }
                        _ => {
                            past.push(format!("build {at}"));
                            assert_ne!(r.built(place(at), is, 64, false, &mut says), NOWHERE);
                        }
                    }
                    live[i].built = Some(all.len());
                    lists.push(List { frame, touches, builds: Some(all.len()), says: in_no_order(says) });
                    all.push(Structure { at, len, back: None, ran: false });
                }
                8 if !live.is_empty() => {
                    let old = live.swap_remove(dice(live.len()));
                    past.push(format!("back {}", old.at));
                    r.given_back(place(old.at), "");
                    old.built.inspect(|&n| all[n].back = Some(frame));
                }
                9..=11 => {
                    past.push("frame".into());
                    r.frame();
                    frame += 1;
                    let says = in_no_order(r.gone());
                    lists.push(List { frame, touches: Vec::new(), builds: None, says });
                }
                _ => {}
            }
            // Some lists run: any that touches nothing an earlier one touches, and all that were begun three frames ago.
            loop {
                let late = lists.first().is_some_and(|l| l.frame + 3 <= frame);
                if lists.is_empty() || !late && dice(3) != 0 {
                    break;
                }
                let free = |i: usize| lists[..i].iter().all(|l| l.touches.iter().all(|a| lists[i].touches.iter().all(|b| a.1 <= b.0 || b.1 <= a.0)));
                let next = if late { 0 } else { Some(dice(lists.len())).filter(|&i| free(i)).unwrap_or(0) };
                let list = lists.remove(next);
                run += 1;
                if let Some(n) = list.builds {
                    past.push(format!("{} runs", all[n].at));
                    memory[all[n].at..][..all[n].len].fill(n);
                    all[n].ran = true;
                }
                for [at, word, old] in list.says {
                    let at = at as usize - base;
                    if old == NOWHERE || words[at].0 == old {
                        words[at] = (word, list.builds.filter(|&n| all[n].at == at).unwrap_or(usize::MAX));
                    }
                }
                let whole = |n: usize| (all[n].at..all[n].at + all[n].len).all(|unit| memory[unit] == n);
                for (at, &(word, n)) in words.iter().enumerate() {
                    assert!(word == NOWHERE || whole(n), "at {at} something is found that is built over: {past:?}");
                }
                for (n, s) in all.iter().enumerate().filter(|(n, s)| s.ran && whole(*n) && s.back.is_none_or(|back| frame < back + GOES as u32)) {
                    assert!(words[s.at].0 != NOWHERE && words[s.at].1 == n, "at {} a structure is whole and not found (given back: {:?}): {past:?}", s.at, s.back);
                }
            }
        }
        r.given_back(stretch, "");
        (0..2 * super::super::field::FRAMES).for_each(|_| {
            r.gone();
            r.frame();
        });
    }
    println!("{run} lists ran");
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

/// A program is not started where an address is nought: nothing of it is in the list then, and it is said which one. (A test once
/// forgot one, and the card stopped.)
#[test]
fn a_program_with_an_address_that_is_none_is_not_started() {
    let (all, list) = super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let start = |at: [u64; 5]| {
        // SAFETY: a list that only writes down what it is told.
        let done = unsafe { super::starts(&list, &[7], [at[0], at[1]], [at[2], at[3], at[4]], 3) };
        (done, std::mem::take(&mut *all.lock().unwrap()).len())
    };
    // (The numbers, five addresses, and the start.)
    assert_eq!(start([0x100, 0x200, 0x300, 0x400, 0x500]), (Ok(()), 7));
    for n in 0..5 {
        let mut at = [0x100, 0x200, 0x300, 0x400, 0x500];
        at[n] = 0;
        assert_eq!(start(at), (Err(format!("a program for builds without an address for its place {}: it is not started", n + 1)), 0));
    }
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
        super::starts(l, words, [from.GetGPUVirtualAddress(); 2], [to.GetGPUVirtualAddress(); 3], groups).unwrap();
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
        let r = Rays::on_a_card(&gpu.device, &crate::render::mapper::Mapper::new(&gpu.device).unwrap(), tier, None, false).expect("the books of it");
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

/// Structures of 256, 512, 1024 ... bytes: which of them have their addresses still, a bit each.
fn there(r: &Rays, before: u64) -> u64 {
    (r.structures.bytes().0 - before) / 256
}

/// A structure of instances names one that is given back, and rays go on through it without its being built anew: the other one keeps its place and its memory until
/// it is, and until the lists from before that are through. However short the card is.
#[test]
fn what_instances_name_stays_while_rays_go_through_them() {
    use super::super::field::FRAMES;
    crate::render::card::TEST_SHORT.set(Some((true, 8 << 30)));
    let made = rays();
    let Some((_gpu, r)) = made else { return };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let build = |at: u64, top: bool| _ = r.built(at, is, 0, top, &mut Vec::new());
    let top = r.take(4096).unwrap();
    let before = r.structures.bytes().0;
    // (So large that some memory has nothing else in it.)
    const LARGE: u64 = 8 << 20;
    let (one, other) = (r.take(LARGE).unwrap(), r.take(512).unwrap());
    [one, other].into_iter().for_each(|at| build(at, false));
    build(top, true);
    assert!(r.may_be_traced(top));
    r.given_back(one, "");
    let memory = r.structures.bytes().1;
    for n in 0..20 {
        r.frame();
        assert!(r.may_be_traced(top), "frame {n}");
        assert_eq!(r.structures.bytes(), (before + LARGE + 512, memory), "frame {n}");
    }
    // Built anew it names the other one alone. Lists that are on their way may still have the old one.
    build(top, true);
    let mut gone = None;
    for n in 1..=3 * FRAMES {
        r.frame();
        assert!(r.may_be_traced(top));
        if r.structures.bytes().0 == before + 512 {
            gone.get_or_insert(n);
        }
    }
    assert_eq!(gone, Some(SETTLES));
    // (A Radeon keeps it for a while even then.)
    assert!(r.structures.bytes().1 < memory || crate::render::card::radeon().is_some(), "and its memory, at once on a card that is short of it");
    crate::render::card::TEST_SHORT.set(None);
}

/// The same where no ray went through it for a while, as in a menu: what it names goes, and rays get nothing in its place until it is built again.
#[test]
fn instances_from_before_a_pause_are_given_to_no_ray() {
    let Some((_gpu, r)) = rays() else { return };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let build = |at: u64, top: bool| _ = r.built(at, is, 0, top, &mut Vec::new());
    let (top, idle) = (r.take(4096).unwrap(), r.take(4096).unwrap());
    let before = r.structures.bytes().0;
    let one = r.take(256).unwrap();
    build(one, false);
    [top, idle].into_iter().for_each(|at| build(at, true));
    assert!(r.may_be_traced(top) && r.may_be_traced(idle));
    // Nothing was given back: however old they are, they are good.
    (0..1000).for_each(|_| r.frame());
    assert!(r.may_be_traced(top) && r.may_be_traced(idle));
    r.given_back(one, "");
    (0..60).for_each(|_| r.frame());
    assert_eq!(there(&r, before), 0, "nobody holds it");
    assert!(!r.may_be_traced(top) && !r.may_be_traced(idle));
    // The log says it, and so does the report on a lost card, which has the age from before the pause as well.
    let kept = "2 times rays were kept from instances that were too old";
    let line = r.line();
    assert!(line.contains(&format!("; instances traced up to 1000 frames after they were built, {kept};")), "{line}");
    let report = |lately: &str| format!("; frames from the build of instances to rays through them: {lately} lately, 1000 at the most, {kept}");
    assert!(super::told().contains(&report("1000")), "{}", super::told());
    let line = r.line();
    assert!(line.contains(&format!("; no instances traced, {kept};")), "{line}");
    assert!(super::told().contains(&report("none")), "{}", super::told());
    // The one that is built again; not in the same frame, in which a list may still go through what was there before.
    build(top, true);
    assert!(!r.may_be_traced(top));
    r.frame();
    assert!(r.may_be_traced(top) && !r.may_be_traced(idle));
    // A structure of geometry is none that names others.
    assert!(r.may_be_traced(one));
}

/// Instances that are traced all the time and never built anew do not hold what they name for ever, and for less long where the card is short of memory. No program gets
/// them from then on, and what they name goes when the lists that have them are through.
#[test]
fn nothing_is_held_for_ever() {
    use crate::render::card::TEST_SHORT;
    TEST_AGED.set(true);
    for (short, longest) in [(true, HELD_SHORT.frames), (false, HELD.frames)] {
        TEST_SHORT.set(Some((short, 8 << 30)));
        let made = rays();
        let Some((_gpu, r)) = made else { return TEST_SHORT.set(None) };
        let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
        let top = r.take(4096).unwrap();
        let before = r.structures.bytes().0;
        let one = r.take(256).unwrap();
        r.built(one, is, 0, false, &mut Vec::new());
        r.built(top, is, 0, true, &mut Vec::new());
        assert!(r.may_be_traced(top));
        r.given_back(one, "");
        let (mut kept, mut gone) = (None, None);
        for n in 1..=longest + 20 {
            r.frame();
            if !r.may_be_traced(top) {
                kept.get_or_insert(n);
            }
            if there(&r, before) == 0 {
                gone.get_or_insert(n);
            }
        }
        // (It was traced for the last time in the frame before.)
        assert_eq!((kept, gone), (Some(longest), Some(longest - 1 + super::super::field::FRAMES)), "short: {short}");
        r.built(top, is, 0, true, &mut Vec::new());
        r.frame();
        assert!(r.may_be_traced(top));
    }
    // By the clock it was built a moment ago, and little waits for it, as in a picture that stands still: however many frames there were, it holds.
    TEST_AGED.set(false);
    let one = Top { when: Instant::now() - HELD.long, ..Top::new(0) };
    assert_eq!([(0, HELD.bytes), (0, HELD.bytes - 1), (1, HELD.bytes)].map(|waits| one.holds_too_long(waits, &HELD, HELD.frames)), [true, false, false]);
    assert!(!Top::new(0).holds_too_long((0, HELD.bytes), &HELD, HELD.frames), "by the clock");
    let Some((_gpu, r)) = rays() else { return TEST_SHORT.set(None) };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let (top, one) = (r.take(4096).unwrap(), r.take(256).unwrap());
    r.built(top, is, 0, true, &mut Vec::new());
    r.given_back(one, "");
    let taken = r.structures.bytes().0;
    for _ in 0..HELD.frames + 20 {
        r.frame();
        assert!(r.may_be_traced(top));
    }
    assert_eq!(r.structures.bytes().0, taken);
    TEST_SHORT.set(None);
}

/// Instances that no ray went through for so many frames, and that nobody built, hold nothing any more; fewer where the card is short of memory.
#[test]
fn what_nobody_uses_holds_nothing() {
    use crate::render::card::TEST_SHORT;
    for (short, lately) in [(true, LATELY_SHORT), (false, LATELY)] {
        TEST_SHORT.set(Some((short, 8 << 30)));
        let Some((_gpu, r)) = rays() else { break };
        let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
        let top = r.take(4096).unwrap();
        r.built(top, is, 0, true, &mut Vec::new());
        (0..100).for_each(|_| r.frame());
        let before = r.structures.bytes().0;
        let one = r.take(256).unwrap();
        assert!(r.may_be_traced(top));
        r.given_back(one, "");
        let gone = (1..=2 * lately).find(|_| {
            r.frame();
            there(&r, before) == 0
        });
        assert_eq!(gone, Some(lately), "short: {short}");
    }
    TEST_SHORT.set(None);
}

/// A world comes back, and all its structures of instances are from before: something is given back in every frame, and no other is traced that would hold it for them. They are
/// refused for one frame and not again, whether a frame's rays are recorded before its build or behind it. (That a build counts as a use is for this.)
#[test]
fn a_world_that_comes_back_has_its_rays_from_the_second_frame_on() {
    for (keeps, rays_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let Some((_gpu, r)) = (if keeps { kept_by_the_card() } else { rays() }) else { return };
        let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
        let build = |at: u64, top: bool| _ = r.built(at, is, 0, top, &mut Vec::new());
        let old = r.take(4096).unwrap();
        build(old, true);
        let gives_back = || {
            let one = r.take(256).unwrap();
            build(one, false);
            r.given_back(one, "");
        };
        for _ in 0..3 * LATELY {
            gives_back();
            r.frame();
        }
        for n in 0..3 * LATELY {
            gives_back();
            if !rays_first {
                build(old, true);
            }
            assert_eq!(r.may_be_traced(old), n != 0, "frame {n}, rays first: {rays_first}, the card keeps the list: {keeps}");
            if rays_first {
                build(old, true);
            }
            r.frame();
        }
    }
}

/// What waited goes in one frame once nobody holds it. The last of it may have been given back later than the last that had something beside it: instances built between the
/// two are too old for the later one.
#[test]
fn the_later_end_of_the_two_fields_counts() {
    let Some((_gpu, r)) = rays() else { return };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let build = |at: u64, beside: u64, top: bool| _ = r.built(at, is, beside, top, &mut Vec::new());
    let quiet = [&r.structures, &r.pool].map(|field| field.bytes().0);
    let [holds, between] = [0; 2].map(|_| r.take(4096).unwrap());
    let [with, without] = [0; 2].map(|_| r.take(256).unwrap());
    build(with, 256, false);
    build(without, 0, false);
    build(holds, 0, true);
    for now in 0..120 {
        match now {
            10 => _ = r.given_back(with, ""),
            19 => build(between, 0, true),
            20 => _ = r.given_back(without, ""),
            _ => {}
        }
        assert!(now > 60 || r.may_be_traced(holds), "frame {now}");
        r.frame();
    }
    assert_eq!([&r.structures, &r.pool].map(|field| field.bytes().0), [quiet[0] + 2 * 4096, quiet[1]], "both are gone");
    assert!(!r.may_be_traced(between));
}

/// A world comes in: something is given back in every frame, for a while without any rays. The first rays go through instances that were built in their frame, and so do all
/// after them; through instances from before that time they go from the second frame of theirs on.
#[test]
fn the_first_rays_of_a_world_are_not_kept_from_it() {
    for keeps in [false, true] {
        let Some((_gpu, r)) = (if keeps { kept_by_the_card() } else { rays() }) else { return };
        let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
        assert_eq!(r.named(), if r.card_keeps() { 8 } else { 7 });
        let (new, old) = (r.take(4096).unwrap(), r.take(4096).unwrap());
        let build = |at: u64, top: bool| _ = r.built(at, is, 0, top, &mut Vec::new());
        build(old, true);
        let gives_back = || {
            let one = r.take(256).unwrap();
            build(one, false);
            r.given_back(one, "");
        };
        for _ in 0..3 * LATELY {
            gives_back();
            r.frame();
        }
        for n in 0..3 * LATELY {
            gives_back();
            [new, old].into_iter().for_each(|top| build(top, true));
            assert_eq!([new, old].map(|top| r.may_be_traced(top)), [true, n != 0], "frame {n}, the card keeps the list: {keeps}");
            r.frame();
        }
        // One that is built in every second frame only, and one that takes what was built in the frame before.
        for n in 0..3 * LATELY {
            gives_back();
            assert_eq!([new, old].map(|top| r.may_be_traced(top)), [true; 2], "frame {n}, before the build");
            build(new, true);
            if n % 2 == 0 {
                build(old, true);
            }
            r.frame();
        }
    }
}

/// The usual course, where each frame builds its instances: what was given back goes after some frames, and nothing is kept from rays.
#[test]
fn what_was_given_back_goes_where_instances_are_built_every_frame() {
    use super::super::field::FRAMES;
    let Some((_gpu, r)) = rays() else { return };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let top = r.take(4096).unwrap();
    let before = r.structures.bytes().0;
    let frame = || {
        r.built(top, is, 0, true, &mut Vec::new());
        assert!(r.may_be_traced(top));
        r.frame();
    };
    (0..30).for_each(|_| frame());
    let one = r.take(256).unwrap();
    r.built(one, is, 0, false, &mut Vec::new());
    frame();
    r.given_back(one, "");
    (0..FRAMES).for_each(|_| frame());
    assert_eq!(there(&r, before), 1, "a list may have it");
    (0..3 * FRAMES).for_each(|_| frame());
    assert_eq!(there(&r, before), 0);
    assert!(!r.line().contains("kept from instances"), "{}", r.line());
}

/// Any course: nothing goes that a ray may meet. A structure of instances may name whatever was not given back so many frames ([`Rays::named`]) before it was built, a list may
/// run for three frames after it was recorded, and one of the frame of a build may go through what was there before it. And whoever builds in every frame is refused nothing.
#[test]
fn nothing_goes_that_a_ray_may_meet() {
    const RUNS: u64 = 4;
    let Some((_gpu, r)) = rays() else { return };
    let is = Built { flags: ALLOW_COMPACTION, sum: 7, small: false };
    let build = |at: u64, beside: u64, top: bool| _ = r.built(at, is, beside, top, &mut Vec::new());
    // (Fourteen structures have a bit each of the bytes that are dealt out, 256 and up, and every second one of those beside them; one of instances has more than all of
    // them.)
    const EACH: u32 = 14;
    let named = if r.card_keeps() { 8 } else { 7 };
    assert_eq!(r.named(), named);
    let bits = |field: &Field, before: u64| (field.bytes().0 - before) / 256 & ((1 << EACH) - 1);
    let before = [&r.structures, &r.pool].map(|field| field.bytes().0);
    let new_top = || r.take(256 << EACH).unwrap();
    let has = |k: usize| [true, k % 2 == 1];
    let mut tops = [0; 3].map(|_| new_top());
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut dice = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    // Each structure's address and since when it is given back; when each of instances was built and which build a ray went through when.
    let mut all: [Option<(u64, Option<u64>)>; EACH as usize] = [None; EACH as usize];
    let mut built = [[None::<u64>; 2]; 3];
    let mut rays_through: Vec<(u64, u64)> = Vec::new();
    let (mut went, mut kept) = (0, 0);
    // (When the last of what went was given back.)
    let mut last_gone = None::<u64>;
    TEST_AGED.set(true);
    // (How often each is built and traced changes from stretch to stretch: always, now and then, never.)
    let mut often = [[1u64; 2]; 3];
    for now in 0..12_000u64 {
        if dice(150) == 0 {
            often = often.map(|_| [[1, 1, 3, 40, 100_000][dice(5) as usize], [1, 1, 2, 12, 100_000][dice(5) as usize]]);
        }
        for (k, one) in all.iter_mut().enumerate() {
            match one {
                None if dice(20) == 0 => {
                    let at = r.take(256 << k).unwrap();
                    build(at, if has(k)[1] { 256 << k } else { 0 }, false);
                    *one = Some((at, None));
                }
                Some((at, since @ None)) if dice(60) == 0 => {
                    r.given_back(*at, "");
                    *since = Some(now);
                }
                _ => {}
            }
        }
        for t in 0..tops.len() {
            // (The engine gives one of instances back and takes another, with lists on their way through the first.)
            if dice(400) == 0 {
                r.given_back(std::mem::replace(&mut tops[t], new_top()), "");
                built[t] = [None; 2];
            }
            let top = tops[t];
            if dice(often[t][0]) == 0 {
                build(top, 0, true);
                built[t] = [Some(now), built[t][0]];
            }
            let [Some(at), before] = built[t] else { continue };
            if dice(often[t][1]) == 0 {
                if r.may_be_traced(top) {
                    let through = [Some(at), before.filter(|_| at == now)];
                    let gone = through.into_iter().flatten().find(|at| last_gone.is_some_and(|since| *at < since + named));
                    assert!(gone.is_none(), "frame {now}: rays through what was built in {gone:?} may meet what was given back in {last_gone:?} and is gone");
                    rays_through.extend(through.into_iter().flatten().map(|at| (now, at)));
                } else {
                    assert!(at != now || before != Some(now - 1), "frame {now}: built in this frame and in the one before, and refused");
                    kept += 1;
                }
            }
        }
        r.frame();
        rays_through.retain(|(traced, _)| traced + RUNS > now);
        let is_there = [bits(&r.structures, before[0]), bits(&r.pool, before[1])];
        for (k, one) in all.iter_mut().enumerate() {
            let Some((_, Some(since))) = *one else { continue };
            let here = is_there.map(|bits| bits & (1 << k) != 0);
            if here != has(k) {
                let meets = rays_through.iter().find(|(_, at)| *at < since + named);
                assert!(meets.is_none(), "frame {now}: one given back in {since} went ({here:?}) while rays of {meets:?} may meet it");
                last_gone = last_gone.max(Some(since));
            }
            if here == [false; 2] {
                *one = None;
                went += 1;
            }
        }
    }
    TEST_AGED.set(false);
    assert!(went > 500 && kept > 50, "{went} went, {kept} times a ray was kept from old ones");
}
