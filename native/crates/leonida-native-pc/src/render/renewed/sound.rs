//! Which rays the card is given (`shaders/replace/sound_rays.hlsli`, of both engines): made-up ones of every kind, through the real compiler and on the card.
//! One without a place or a way meets nothing and never reaches the card as it is; every other is what it was, and meets what it met.
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use super::super::pipelines::tests::compiled;
use super::super::testgpu::{Gpu, committed};

const OURS: &str = include_str!("../../../../../pack/shaders/replace/sound_rays.hlsli");
const THE_OTHER_ENGINES: &str = include_str!("../../../../../../shaders/replace/sound_rays.hlsli");

/// What the file has for the builds with fast floats: the ends are told by the bits too.
const ENDS: &str = "#define SOUND_ENDS\n";

/// What this engine's file may have besides: a ray that begins before its place begins at it, at 0 and not at -0. (The other engine's has it since both have
/// their first release with these builds; its sources see to it themselves as well.)
const FROM_THE_PLACE: [(&str, &str); 3] = [
    ("uint near_bits(float end)\n{\n    uint bits = asuint(end);\n    return bits - 0x80000000u <= 0x7F800000u ? 0u : bits;\n}\n", ""),
    ("near_bits(ray.TMin)", "end_bits(ray.TMin)"),
    ("    if (asuint(ray.TMin) - 0x80000000u <= 0x7F800000u)\n        ray.TMin = 0.0f;\n", ""),
];
fn from_the_place(header: &str) -> bool {
    header.contains(FROM_THE_PLACE[1].0)
}

/// The files, each with that switch and without. (The other engine's is asked with it where it has it: the two engines may come by it one after the other.)
fn headers() -> Vec<(String, bool)> {
    let has = |file: &str| file.contains("#ifdef SOUND_ENDS");
    assert!(has(OURS) && from_the_place(OURS));
    let with = [OURS, THE_OTHER_ENGINES].into_iter().filter(|file| has(file)).map(|file| (format!("{ENDS}{file}"), true));
    with.chain([OURS, THE_OTHER_ENGINES].map(|file| (file.to_owned(), false))).collect()
}

/// The code of the file as the Radeons under Windows have it compiled since 29 December 2026.
const RADEONS: &str = "
    bool ray_is_sound(RayDesc ray)
    {
        uint3 origin = asuint(ray.Origin) & 0x7FFFFFFFu;
        uint3 direction = asuint(ray.Direction) & 0x7FFFFFFFu;
        return all(origin < 0x7F800000u) && all(direction < 0x7F800000u) && any(direction >= 0x00800000u);
    }
    RayDesc sound_ray(RayDesc ray)
    {
        if (!ray_is_sound(ray))
        {
            ray.Origin = 0.0f;
            ray.Direction = float3(0.0f, 0.0f, 1.0f);
        }
        return ray;
    }
    #define TraceRayInline(structure, flags, mask, ray) \\
        TraceRayInline(structure, flags, ray_is_sound(ray) ? uint(mask) : 0u, sound_ray(ray))
";

/// A ray as `RayDesc` has it: where it begins, its near end, its way, its far end.
type Ray = [f32; 8];

/// How the programs here read ray `n`: as it lies there (denormal numbers and all), or `MADE`, each number multiplied by the last word of the list, a one
/// nobody told the compiler of: so it is made by an operation whose result the compiler may suppose to be a number.
const READ: &str = "
    ByteAddressBuffer rays : register(t1);
    RWByteAddressBuffer said : register(u0);
    RayDesc ray_of(uint n) {
        float4 near = asfloat(rays.Load4(32 * n)), far = asfloat(rays.Load4(32 * n + 16));
    #if MADE
        float one = asfloat(rays.Load(WORDS * 4));
        near *= one;
        far *= one;
    #endif
        RayDesc ray = { near.xyz, near.w, far.xyz, far.w };
        return ray;
    }";

/// A stand-in for the query, which keeps what its `TraceRayInline` gets. (It stands ahead of the file, whose macro would take its own name for a call.)
const STAND_IN: &str = "
    struct Given {
        uint mask; RayDesc ray;
        void TraceRayInline(uint structure, uint flags, uint m, RayDesc r) { mask = m; ray = r; }
    };";

/// Writes what `TraceRayInline` gets.
const GIVEN: &str = "
    [RootSignature(\"SRV(t0), SRV(t1), UAV(u0)\")] [numthreads(1, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        RayDesc ray = ray_of(n);
        Given q;
        q.TraceRayInline(0u, 0u, 0xE5u, ray);
        said.Store4(48 * n, asuint(float4(q.ray.Origin, q.ray.TMin)));
        said.Store4(48 * n + 16, asuint(float4(q.ray.Direction, q.ray.TMax)));
        said.Store4(48 * n + 32, uint4(q.mask, 0, 0, 0));
    }";

/// Traces it, and writes everything a program may read of what it met.
const TRACED: &str = "
    RaytracingAccelerationStructure scene : register(t0);
    [RootSignature(\"SRV(t0), SRV(t1), UAV(u0)\")] [numthreads(1, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        RayDesc ray = ray_of(n);
        RayQuery<RAY_FLAG_FORCE_OPAQUE> q;
        q.TraceRayInline(scene, RAY_FLAG_NONE, 0xFFu, ray);
        q.Proceed();
        uint status = q.CommittedStatus();
        uint4 what = 0u, more = 0u;
        if (status == COMMITTED_TRIANGLE_HIT) {
            what = uint4(q.CommittedInstanceIndex(), q.CommittedPrimitiveIndex(), asuint(q.CommittedTriangleBarycentrics()));
            more.x = q.CommittedTriangleFrontFace() ? 1u : 2u;
        }
        said.Store4(48 * n, uint4(status, asuint(q.CommittedRayT()), more.xy));
        said.Store4(48 * n + 16, what);
        said.Store4(48 * n + 32, asuint(float4(q.WorldRayOrigin(), q.RayTMin())));
    }";

/// A program of `main` behind `header`, for a list of `count` rays, which it reads `made` or as they lie there.
fn program_of(header: &str, main: &str, count: usize, made: bool) -> Option<Vec<u8>> {
    compiled("cs_6_6", &format!("{STAND_IN}\n{header}\n#define WORDS {}u\n#define MADE {}\n{READ}\n{main}", 8 * count, u8::from(made)))
}
fn program(header: &str, main: &str, count: usize) -> Option<Vec<u8>> {
    program_of(header, main, count, true)
}

/// Runs `code` once for each of `rays`, the structure at `scene` (0: none is read): twelve words of each.
fn said(gpu: &Gpu, code: &[u8], scene: u64, rays: &[Ray]) -> Vec<[u32; 12]> {
    let bytes: Vec<u8> = rays.iter().flatten().chain([&1.0]).flat_map(|f| f.to_bits().to_le_bytes()).collect();
    let list = committed(&gpu.device, D3D12_HEAP_TYPE_UPLOAD, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&list, 0, &bytes);
    let size = 48 * rays.len() as u64;
    let out = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, size, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    // SAFETY: plain creations out of a program that says itself what it binds, and a list that has run before what it uses goes.
    unsafe {
        let root: ID3D12RootSignature = gpu.device.CreateRootSignature(0, code).unwrap();
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        let pipeline: ID3D12PipelineState = gpu.device.CreateComputePipelineState(&desc).unwrap();
        std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
        gpu.run(|l| {
            l.SetComputeRootSignature(&root);
            l.SetPipelineState(&pipeline);
            // (Any address will do where no ray is traced.)
            l.SetComputeRootShaderResourceView(0, if scene == 0 { list.GetGPUVirtualAddress() } else { scene });
            l.SetComputeRootShaderResourceView(1, list.GetGPUVirtualAddress());
            l.SetComputeRootUnorderedAccessView(2, out.GetGPUVirtualAddress());
            l.Dispatch(rays.len() as u32, 1, 1);
        });
    }
    let words: Vec<u32> = gpu.read_buffer(&out, 0, size).as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
    words.as_chunks::<12>().0.to_vec()
}

/// Numbers that look like any, the same in every run.
fn random(seed: &mut u64) -> f32 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    ((*seed >> 40) as f32 / (1u64 << 23) as f32) - 1.0
}

/// The rule, said once more on the processor.
fn has_a_place_and_a_way(r: &Ray) -> bool {
    r[..3].iter().chain(&r[4..7]).all(|f| f.is_finite()) && r[4..7].iter().any(|f| f.abs() >= f32::MIN_POSITIVE)
}
fn has_ends(r: &Ray) -> bool {
    r[3] >= 0.0 && r[3] <= r[7]
}

const GOOD: Ray = [0.3, -0.2, -20.0, 0.0, 0.1, 0.05, 1.0, 1000.0];

/// `ray` with what is not a number, or not finite, in each of its components, and in each two or three of them.
fn broken(ray: Ray, at: std::ops::Range<usize>) -> impl Iterator<Item = Ray> {
    const NO: [u32; 6] = [0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0xFFC0_0000, 0x7F80_0001, 0xFFFF_FFFF];
    (1..1usize << at.len()).flat_map(move |some| {
        let at = at.clone();
        NO.into_iter().map(move |no| {
            let mut ray = ray;
            at.clone().enumerate().filter(|(n, _)| some >> n & 1 == 1).for_each(|(_, k)| ray[k] = f32::from_bits(no));
            ray
        })
    })
}

/// Rays the card is not to get as they are.
fn without_a_place_or_a_way() -> Vec<Ray> {
    let way = |d: [f32; 3]| [GOOD[0], GOOD[1], GOOD[2], GOOD[3], d[0], d[1], d[2], GOOD[7]];
    let small = [0.0, -0.0, f32::from_bits(1), -f32::from_bits(1), f32::from_bits(0x007F_FFFF), -f32::from_bits(0x007F_FFFF)];
    let nowhere = small.into_iter().flat_map(|x| small.into_iter().flat_map(move |y| small.into_iter().map(move |z| [x, y, z])));
    let mut all: Vec<Ray> = broken(GOOD, 0..3).chain(broken(GOOD, 4..7)).chain(nowhere.map(way)).collect();
    // (And with nothing else in the direction: one component that is infinite is no way either.)
    all.extend(broken(way([0.0; 3]), 4..7));
    assert!(all.iter().all(|r| !has_a_place_and_a_way(r) && has_ends(r)));
    all
}

/// Rays that begin before their place, and what is asked of them where the file sees to that: the same from the place on. With one of the wrong way round.
fn before_the_place() -> Vec<(Ray, Ray)> {
    let least = f32::MIN_POSITIVE;
    let nears = [-1.0, -0.01, -least, -f32::from_bits(1), -f32::MAX, f32::NEG_INFINITY, -0.0];
    let ends = nears.into_iter().flat_map(|near| [5.0, 1000.0, 0.0, f32::INFINITY].map(|far| (near, far)));
    let mut rays: Vec<Ray> = ends.map(|(near, far)| [GOOD[0], GOOD[1], GOOD[2], near, GOOD[4], GOOD[5], GOOD[6], far]).collect();
    // (Some that meet something, for a miss to be seen.)
    let mut seed = 0xBEF0;
    rays.extend((0..512).map(|n| {
        let mut r = || random(&mut seed);
        [6.0 * r(), 6.0 * r(), -20.0 + 3.0 * r(), nears[n % nears.len()], 0.4 * r(), 0.4 * r(), 1.0 + 0.5 * r(), 1000.0]
    }));
    rays.into_iter().map(|ray| (ray, std::array::from_fn(|k| if k == 3 { 0.0 } else { ray[k] }))).collect()
}

/// Rays whose ends are the wrong way round, behind the beginning, or no numbers.
fn without_ends() -> Vec<Ray> {
    let ends = |near: f32, far: f32| {
        let mut ray = GOOD;
        (ray[3], ray[7]) = (near, far);
        ray
    };
    let (none, minus, least) = (f32::NAN, f32::from_bits(0xFFC0_0000), f32::MIN_POSITIVE);
    let all = [
        [none, 5.0], [minus, 5.0], [0.0, none], [0.0, minus], [none, none], [0.5, none], [f32::from_bits(0x7F80_0001), 5.0], [0.0, f32::from_bits(0xFF80_0001)],
        [2.0, 1.0], [least, 0.0], [f32::INFINITY, 1.0], [f32::INFINITY, f32::MAX], [0.0, -1.0], [0.0, f32::NEG_INFINITY], [-2.0, -1.0], [-1.0, -2.0], [-1.0, -1.0],
        [f32::NEG_INFINITY, f32::NEG_INFINITY], [f32::NEG_INFINITY, none], [-1.0, minus], [-least, -least], [0.0, -least],
    ];
    let all: Vec<Ray> = all.map(|[near, far]| ends(near, far)).into();
    assert!(all.iter().all(|r| has_a_place_and_a_way(r) && !has_ends(r)));
    all
}

/// Rays there is nothing wrong with, those at the edge of the rule among them.
fn sound() -> Vec<Ray> {
    let least = f32::MIN_POSITIVE;
    let mut all = vec![GOOD];
    // (One component of the direction is enough, however small; the others may be anything finite. The largest numbers are numbers.)
    for k in 0..3 {
        for (one, others) in [(1.0, 0.0), (-1.0, -0.0), (least, 0.0), (-least, f32::from_bits(1)), (f32::MAX, 0.0), (-f32::MAX, f32::MAX)] {
            let mut ray = GOOD;
            ray[4..7].fill(others);
            ray[4 + k] = one;
            all.push(ray);
        }
        for far in [f32::MAX, -f32::MAX, 0.0, -0.0, f32::from_bits(1)] {
            let mut ray = GOOD;
            ray[k] = far;
            all.push(ray);
        }
    }
    // (Those that begin at -0: `before_the_place`.)
    for [near, far] in [[0.0, 0.0], [0.0, -0.0], [0.0, f32::INFINITY], [1.0, 1.0], [f32::INFINITY, f32::INFINITY], [0.0, f32::MAX], [19.0, 30.0]] {
        let mut ray = GOOD;
        (ray[3], ray[7]) = (near, far);
        all.push(ray);
    }
    let mut seed = 0x2912_2026;
    all.extend((0..4096).map(|n| {
        let mut r = || random(&mut seed);
        let (near, far) = if n % 3 == 0 { (12.0 * r().abs(), 12.0 + 20.0 * r().abs()) } else { (0.0, 1000.0) };
        [6.0 * r(), 6.0 * r(), -20.0 + 3.0 * r(), near, 0.4 * r(), 0.4 * r(), 1.0 + 0.5 * r(), far]
    }));
    assert!(all.iter().all(|r| has_a_place_and_a_way(r) && has_ends(r)));
    all
}

fn bits(ray: &Ray) -> [u32; 8] {
    ray.map(f32::to_bits)
}

/// A denormal number may come out of a multiplication as 0 of its sign, and one that is no number as another such.
fn alike(is: u32, was: u32) -> bool {
    let (i, w) = (f32::from_bits(is), f32::from_bits(was));
    is == was || w.is_subnormal() && is == was & 0x8000_0000 || i.is_nan() && w.is_nan()
}

/// What reaches `TraceRayInline`: a sound ray as it is, bit for bit and with its mask; any other with no instance to meet, from a place, along a way and
/// between ends that are sound. Its own ends stay where they are: a program may read the far one of a ray that met nothing.
#[test]
fn the_card_gets_sound_rays_alone() {
    let (nowhere, endless, sound) = (without_a_place_or_a_way(), without_ends(), sound());
    let rays = [nowhere.clone(), endless.clone(), sound.clone()].concat();
    for ((header, ends), made) in headers().into_iter().flat_map(|of| [(of.clone(), true), (of, false)]) {
        let (Some(gpu), Some(code)) = (Gpu::get(), program_of(&header, GIVEN, rays.len(), made)) else { return };
        for (ray, got) in rays.iter().zip(said(&gpu, &code, 0, &rays)) {
            let (is, was): ([u32; 8], _) = (std::array::from_fn(|k| got[k]), bits(ray));
            let (given, mask) = (is.map(f32::from_bits), got[8]);
            let kept = |at: std::ops::Range<usize>| at.clone().all(|k| if made { alike(is[k], was[k]) } else { is[k] == was[k] });
            if !has_a_place_and_a_way(ray) {
                assert_eq!((mask, has_a_place_and_a_way(&given), has_ends(&given)), (0, true, true), "{ray:?} came as {given:?} (ends: {ends})");
                assert!(kept(3..4) && kept(7..8), "{ray:?} lost its ends: {given:?} (ends: {ends})");
            } else if has_ends(ray) {
                assert!(mask == 0xE5 && kept(0..8), "{ray:?} came as {given:?}, mask {mask:#x} (ends: {ends})");
            } else if ends {
                assert_eq!((mask, has_a_place_and_a_way(&given), has_ends(&given)), (0, true, true), "{ray:?} came as {given:?}");
            }
        }
        if !ends || !from_the_place(&header) {
            continue;
        }
        let (before, from): (Vec<Ray>, Vec<Ray>) = before_the_place().into_iter().unzip();
        let code = program_of(&header, GIVEN, before.len(), made).unwrap();
        for ((ray, want), got) in before.iter().zip(&from).zip(said(&gpu, &code, 0, &before)) {
            // (0 itself, and not -0, from which a ray meets nothing on some cards. The smallest of all, multiplied, is -0 on some.)
            let same = got[3] == 0 && (0..8).all(|k| if made { alike(got[k], want[k].to_bits()) } else { got[k] == want[k].to_bits() });
            assert!(got[8] == 0xE5 && same, "{ray:?} came as {:?}, mask {:#x}", std::array::from_fn::<f32, 8, _>(|k| f32::from_bits(got[k])), got[8]);
        }
    }
}

/// Behind the file a sound ray meets what it met without, to the last bit, and every other nothing. (Those others are never given to the card without it.)
#[test]
fn sound_rays_meet_what_they_met_and_the_others_nothing() {
    let (bad, sound) = ([without_a_place_or_a_way(), without_ends()].concat(), sound());
    let Some(gpu) = Gpu::get() else { return };
    let Some(scene) = Scene::new(&gpu) else {
        println!("skipped: no rays out of ordinary programs on this card");
        return;
    };
    let Some(plain) = program("", TRACED, sound.len()) else { return };
    let plain = said(&gpu, &plain, scene.at(), &sound);
    let hits = plain.iter().filter(|s| s[0] == 1).count();
    assert!(hits > 500 && plain.len() - hits > 500, "{hits} of {} rays hit something", plain.len());
    let differ = |a: &[u32; 12], b: &[u32; 12]| a.iter().zip(b).any(|(a, b)| !alike(*a, *b));
    assert!(plain.iter().filter(|s| s[0] == 1).any(|a| differ(a, &plain[0])), "all alike");
    for (header, ends) in headers() {
        let guarded = said(&gpu, &program(&header, TRACED, sound.len()).unwrap(), scene.at(), &sound);
        for ((ray, was), is) in sound.iter().zip(&plain).zip(&guarded) {
            assert!(!differ(is, was), "{ray:?} met {is:x?}, not {was:x?} (ends: {ends})");
        }
        let bad: Vec<Ray> = bad.iter().filter(|r| ends || has_ends(r)).copied().collect();
        for (ray, is) in bad.iter().zip(said(&gpu, &program(&header, TRACED, bad.len()).unwrap(), scene.at(), &bad)) {
            let far = if has_ends(ray) { ray[7] } else { 0.0 };
            assert_eq!((is[0], is[1], is[4..8].to_vec()), (0, far.to_bits(), vec![0; 4]), "{ray:?} met something (ends: {ends})");
        }
        if !ends || !from_the_place(&header) {
            continue;
        }
        // What begins before its place meets what it meets from there on.
        let (before, from): (Vec<Ray>, Vec<Ray>) = before_the_place().into_iter().unzip();
        let want = said(&gpu, &program("", TRACED, from.len()).unwrap(), scene.at(), &from);
        assert!(want.iter().filter(|s| s[0] == 1).count() > 60);
        for ((ray, was), is) in before.iter().zip(&want).zip(said(&gpu, &program(&header, TRACED, before.len()).unwrap(), scene.at(), &before)) {
            assert!(!differ(&is, was), "{ray:?} met {is:x?}, not {was:x?}");
        }
    }
    println!("{hits} of {} sound rays hit something, with the file and without; {} others met nothing", sound.len(), bad.len());
    let complaints = gpu.complaints();
    assert!(complaints.is_empty(), "{}", complaints.join(" | "));
}

/// Without its switch the file compiles to what the Radeons under Windows have, byte for byte: nobody there makes a program again for the others' sake. And
/// both engines have the same, but for what is said in it.
#[test]
fn the_file_is_one_and_a_radeons_programs_stay() {
    let code = |file: &str| file.lines().map(|l| l.split("//").next().unwrap().trim_end()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    match THE_OTHER_ENGINES.contains("#ifdef SOUND_ENDS") {
        true => {
            let (mut ours, theirs) = (code(OURS), code(THE_OTHER_ENGINES));
            for (what, there) in FROM_THE_PLACE.iter().filter(|(what, _)| !theirs.contains(what.trim_end())) {
                assert!(ours.contains(what), "{what}");
                ours = ours.replacen(what, there, 1);
            }
            assert_eq!(ours, theirs);
        }
        false => assert!(code(OURS).contains(&code(THE_OTHER_ENGINES)[..200])),
    }
    for main in [GIVEN, TRACED] {
        let Some(was) = program(RADEONS, main, 1) else { return };
        assert!([OURS, THE_OTHER_ENGINES].iter().all(|file| program(file, main, 1).unwrap() == was), "a Radeon's program is another");
        assert!(program(&format!("{ENDS}{OURS}"), main, 1).unwrap() != was, "the ends are not looked at");
    }
}

/// Triangles in two instances, one of them turned and made larger.
struct Scene {
    top: ID3D12Resource,
    _below: Vec<ID3D12Resource>,
}

impl Scene {
    fn at(&self) -> u64 {
        // SAFETY: a plain query.
        unsafe { self.top.GetGPUVirtualAddress() }
    }

    /// Memory for one structure.
    fn room(gpu: &Gpu, bytes: u64) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation.
        unsafe { gpu.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE, None, &mut made) }.unwrap();
        made.unwrap()
    }

    fn new(gpu: &Gpu) -> Option<Scene> {
        let device: ID3D12Device5 = gpu.device.cast().ok()?;
        let mut can = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
        // SAFETY: a plain query with the structure it is for.
        unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS5, (&raw mut can).cast(), size_of_val(&can) as u32) }.ok()?;
        if can.RaytracingTier.0 < D3D12_RAYTRACING_TIER_1_1.0 {
            return None;
        }
        let mut seed = 0x7ACE;
        let corners: Vec<f32> = (0..200)
            .flat_map(|_| {
                let at = [8.0 * random(&mut seed), 8.0 * random(&mut seed), 6.0 * random(&mut seed)];
                (0..9).map(|n| at[n % 3] + 1.6 * random(&mut seed)).collect::<Vec<_>>()
            })
            .collect();
        let upload = |bytes: &[u8]| {
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_UPLOAD, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
            gpu.write_buffer(&buffer, 0, bytes);
            buffer
        };
        // SAFETY: the caller's: a plain query.
        let at = |b: &ID3D12Resource| unsafe { b.GetGPUVirtualAddress() };
        let corners_at = upload(&corners.iter().flat_map(|f| f.to_bits().to_le_bytes()).collect::<Vec<_>>());
        let geometry = D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
            Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                    IndexFormat: DXGI_FORMAT_UNKNOWN,
                    VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                    VertexCount: corners.len() as u32 / 3,
                    VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: at(&corners_at), StrideInBytes: 12 },
                    ..Default::default()
                },
            },
        };
        let mut kept = vec![corners_at];
        let mut build = |kind, count, what: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0| {
            let inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                Type: kind,
                Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
                NumDescs: count,
                DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                Anonymous: what,
            };
            let mut sizes = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
            // SAFETY: descriptions that outlive the calls; the list has run before the memory it works in goes.
            unsafe {
                device.GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut sizes);
                let work = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, sizes.ScratchDataSizeInBytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
                let to = Scene::room(gpu, sizes.ResultDataMaxSizeInBytes);
                let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: at(&to),
                    Inputs: inputs,
                    SourceAccelerationStructureData: 0,
                    ScratchAccelerationStructureData: at(&work),
                };
                gpu.run(|l| l.BuildRaytracingAccelerationStructure(&desc, None));
                to
            }
        };
        let below = build(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL, 1, D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &geometry });
        // (Rows of three by four, then the number with the mask behind it, no flags, and what stands there.)
        let instance = |rows: [f32; 12], n: u32| {
            let mut words = rows.map(f32::to_bits).to_vec();
            let of = at(&below);
            words.extend([n | 0xFF << 24, 0, of as u32, (of >> 32) as u32]);
            words.into_iter().flat_map(u32::to_le_bytes).collect::<Vec<u8>>()
        };
        let (c, s) = (0.8 * 1.5, 0.6 * 1.5);
        let instances = [
            instance([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0], 0),
            instance([c, -s, 0.0, 1.0, s, c, 0.0, -2.0, 0.0, 0.0, 1.5, 9.0], 1),
        ];
        let instances = upload(&instances.concat());
        let top = build(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL, 2, D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: at(&instances) });
        kept.extend([below, instances]);
        Some(Scene { top, _below: kept })
    }
}
