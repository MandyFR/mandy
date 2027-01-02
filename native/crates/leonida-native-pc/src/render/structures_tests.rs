//! Structures from the engine's records to what rays hit in them: built, brought up to date, made smaller, traced, and the corners of what was
//! hit looked up.
use super::super::super::rays::{ALLOW_COMPACTION, ALLOW_UPDATE, Inputs, TOP};
use super::super::super::records;
use super::*;

const TRACES: u64 = 0x7ace;
/// Both sides of what is kept of a triangle as one word.
const KEPT: &str = include_str!("../../../../pack/shaders/replace/kept_normal.hlsli");
/// A ray for each of eight places along x, two apart. For each: how far away it hit and what (a hundred numbers of instances, geometries and
/// triangles), and the hit triangle's corners as they are kept in the pool. Where a word is kept: three corners that face the same way.
const RAYS: &str = "
    RaytracingAccelerationStructure scene : register(t248, space1);
    RWByteAddressBuffer places : register(u248, space1);
    RWByteAddressBuffer pool : register(u254, space1);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(8, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        RayDesc ray;
        ray.Origin = float3(2 * n + 0.25, 0.25, -10);
        ray.Direction = float3(0, 0, 1);
        ray.TMin = 0;
        ray.TMax = 1000;
        RayQuery<RAY_FLAG_FORCE_OPAQUE> q;
        q.TraceRayInline(scene, 0, 0xff, ray);
        q.Proceed();
        uint2 hit = 0;
        float3 corner[3] = { float3(0, 0, 0), float3(0, 0, 0), float3(0, 0, 0) };
        uint all = 0;
        if (q.CommittedStatus() == COMMITTED_TRIANGLE_HIT) {
            uint g = q.CommittedGeometryIndex(), t = q.CommittedPrimitiveIndex();
            hit = uint2(asuint(q.CommittedRayT()), q.CommittedInstanceID() * 10000 + g * 100 + t);
            uint at = places.Load(4 * q.CommittedInstanceIndex());
            if (at == 0xffffffff) all = 0xffffffff;
            else {
                uint count = pool.Load(at), first = pool.Load(at + 4 + 4 * g);
                all = pool.Load(at + 4 + 4 * count);
                for (uint c = 0; c < 3; ++c) corner[c] = asfloat(pool.Load3(at + 4 * (count + 2) + 36 * (first + t) + 12 * c));
                if (count == 0) {
                    all = pool.Load(at + 8 + 4 * pool.Load(at + 4));
                    uint word = kept_at(pool, at, g, t);
                    float3x3 kept = word == 0xffffffff ? (float3x3)0 : kept_corners(pool.Load(word));
                    for (uint k = 0; k < 3; ++k) corner[k] = kept[k];
                }
            }
        }
        o.Store2(48 * n, hit);
        o.Store(48 * n + 8, all);
        for (uint c = 0; c < 3; ++c) o.Store3(48 * n + 12 + 12 * c, asuint(corner[c]));
    }";

#[derive(Debug, Clone, Copy)]
struct Hit {
    far: f32,
    what: u32,
    all: u32,
    corners: [[f32; 3]; 3],
    /// They come from the one word that is kept: not the triangle's own, but three that face as it does.
    by_word: bool,
}
const MISS: Hit = Hit { far: 0.0, what: 0, all: 0, corners: [[0.0; 3]; 3], by_word: false };

/// (Corners to the bit. A word says which way they face, and no more.)
impl PartialEq for Hit {
    fn eq(&self, other: &Self) -> bool {
        let as_one = |a: [f32; 3], b: [f32; 3]| a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-4);
        let same = if self.by_word || other.by_word { as_one(facing(self), facing(other)) } else { self.corners == other.corners };
        (self.far, self.what, self.all) == (other.far, other.what, other.all) && same
    }
}

/// Where the test has its things, behind [`HIGH`].
const INSTANCES: u64 = HIGH + 0x4000;
const SIZES: u64 = RESULTS + 0x4000;

struct Scene {
    d: Desk,
    program: usize,
}

impl Scene {
    fn new() -> Option<Scene> {
        Self::with(None)
    }

    /// `told`: a list that writes down what it is told, in place of the card's.
    fn with(told: Option<ID3D12GraphicsCommandList7>) -> Option<Scene> {
        Self::of(TRACES, told)
    }

    /// `hash`: what the program that traces is known by.
    fn of(hash: u64, told: Option<ID3D12GraphicsCommandList7>) -> Option<Scene> {
        Self::made(hash, told, false)
    }

    /// `words`: its pack has the programs that look triangles up, as a player's has. So one word is kept of each, and not its corners.
    fn keeping(words: bool) -> Option<Scene> {
        Self::made(TRACES, None, words)
    }

    fn made(hash: u64, told: Option<ID3D12GraphicsCommandList7>, words: bool) -> Option<Scene> {
        let code = compiled("cs_6_6", &[KEPT, RAYS].concat())?;
        let data = Data {
            stage: COMPUTE,
            roots: [vec![], vec![248], vec![ROOT_UAV, 248, 254]],
            raw_srvs: vec![[248, u32::from(TABLE_A), 1, 1]],
            ..Data::default()
        };
        let object = Object { programs: vec![(5, hash)], parts: vec![] };
        let mut programs = vec![(hash, 3, 0, data.written(), code)];
        if words {
            programs.extend(super::super::super::renewed::faces::as_a_pack_has_them().into_iter().map(|(hash, code)| (hash, 3, 0, Data { stage: COMPUTE, ..Data::default() }.written(), code)));
            programs.sort_by_key(|p| p.0);
        }
        let mut d = Desk::with(super::super::super::testgpu::Gpu::get()?, "rays", &programs, &[object], false, told)?;
        assert_eq!(d.r.programs.keeps_faces(), words);
        let table = d.layout(2, &[(3, 1)], &[], &[]);
        let program = d.m.take(0x130);
        put(program + 0x108, [0xffu8, 0xff, TABLE_A, 0xff]);
        put(program + 0xe8 + 16, table);
        put(program + 0x10e, [CONSTANTS, 1]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, 1usize);
        d.set(at::PROGRAM, program);
        let (_, _, _, unordered) = Pipe::Compute.values();
        d.set(unordered, RESULTS);
        Some(Scene { d, program })
    }

    /// A geometry of triangles in the engine's own words.
    fn geometry(&self, formats: [u32; 2], counts: [u32; 2], transform: u64, numbers_at: u64, corners_at: u64, stride: u64) -> [u64; 7] {
        let both = |a: [u32; 2]| u64::from(a[0]) | u64::from(a[1]) << 32;
        [1 << 32, transform, both(formats), both(counts), numbers_at, corners_at, stride]
    }

    /// The engine's record of a structure, and memory for it as the engine takes it.
    fn record(&mut self, flags: u32, geometries: &[[u64; 7]], size_to: usize) -> (usize, u64) {
        let list = self.d.m.take(56 * geometries.len());
        geometries.iter().enumerate().for_each(|(i, g)| put(list + 56 * i, *g));
        self.record_of(Inputs::new(1, flags, geometries.len() as u32, list as u64), size_to)
    }

    fn record_of(&mut self, of: Inputs, size_to: usize) -> (usize, u64) {
        let record = self.d.m.take(0x40);
        put(record + 0x20, size_to);
        put(record + 0x28, of);
        // SAFETY: what was just written.
        let sizes = unsafe { self.d.r.rays.sizes_of(record + 0x28) };
        put(record, sizes);
        (record, self.d.r.rays.take(sizes[0]).expect("memory for a structure"))
    }

    /// A buffer of the engine's that takes a size.
    fn size_object(&mut self, at: u64) -> usize {
        let object = self.d.m.take(0x40);
        put(object + 0x38, at);
        object
    }

    /// Instances (an identity moved along x, its number, its structure) and a structure of them, bound to the program.
    fn top(&mut self, instances: &[(f32, u32, u64)]) {
        for (i, &(x, number, of)) in instances.iter().enumerate() {
            let rows = [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
            let mut words = rows.to_vec();
            words.extend([number | 0xff << 24, 0, of as u32, (of >> 32) as u32]);
            self.d.write(INSTANCES + 64 * i as u64, &words);
        }
        let (record, to) = self.record_of(Inputs::new(TOP, 8, instances.len() as u32, INSTANCES), 0);
        // SAFETY: records of the test's.
        unsafe { self.d.rec.build(&[record], &[to], &[]) };
        self.show(to);
    }

    /// The view of a structure, bound to the program.
    fn show(&mut self, at: u64) {
        let mut desc = [0u32; 10];
        (desc[1], desc[4], desc[5]) = (11, at as u32, (at >> 32) as u32);
        let words = records::of_object(false, Name::default(), Some(&desc), records::NOWHERE).expect("a view of a structure");
        assert_eq!(records::structure_of(&words), Some(at));
        let record = self.d.m.of(words);
        self.d.bind(0, 3, record);
        self.d.raise(engine::DISPATCH_MASK);
    }

    fn hits(&mut self) -> Vec<Hit> {
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { self.d.rec.dispatch([1, 1, 1], None) };
        let float = |w: &u32| f32::from_bits(*w);
        let by_word = self.d.r.programs.keeps_faces();
        let hit = |w: &[u32]| Hit { far: float(&w[0]), what: w[1], all: w[2], corners: std::array::from_fn(|c| std::array::from_fn(|i| float(&w[3 + 3 * c + i]))), by_word };
        self.d.results(96).chunks(12).map(hit).collect()
    }
}

/// A triangle over the first ray's place, `x` to the right, `z` away, with its corners in this order.
fn corners(x: f32, z: f32) -> [[f32; 3]; 3] {
    [[x, 0.0, z], [x + 1.0, 0.0, z], [x, 1.0, z]]
}
fn hit(what: u32, z: f32, all: u32, x: f32) -> Hit {
    Hit { far: z + 10.0, what, all, corners: corners(x, z), by_word: false }
}

#[test]
fn rays_hit_what_the_engine_described() {
    // (With the triangles' corners kept beside a structure, and with a word of each.)
    [false, true].into_iter().for_each(rays_hit_what_was_described);
}

/// Which way a hit triangle faces, by what is kept of it.
fn facing(hit: &Hit) -> [f32; 3] {
    let [a, b, c] = hit.corners;
    let (u, w): ([f32; 3], [f32; 3]) = (std::array::from_fn(|i| b[i] - a[i]), std::array::from_fn(|i| c[i] - a[i]));
    let n = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
    let long = n.iter().map(|v| v * v).sum::<f32>().sqrt();
    n.map(|v| if long == 0.0 { 0.0 } else { v / long })
}

/// Triangles that lean each another way, in front of the first three rays: two in one geometry with numbers, one in another with rows of its own that mirror it.
/// `lean`: how much.
fn leaning(s: &mut Scene, lean: f32) -> (usize, u64) {
    leaning_of(s, lean, ALLOW_UPDATE | 4, 0)
}

fn leaning_of(s: &mut Scene, lean: f32, flags: u32, size: usize) -> (usize, u64) {
    let (plain, numbers) = (HIGH + 0x100, HIGH + 0x400);
    put_leaning(s, lean);
    s.d.write(numbers, &[1 << 16, 2 | 4 << 16, 3 | 5 << 16]);
    // (From the first one's place to that of the third ray, which goes through the middle of it and not along its edge, and its far side in front.)
    let moved = s.d.m.of([-1.0f32, 0.0, 0.0, 4.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0]);
    let first = s.geometry([57, 6], [6, 6], 0, numbers, plain, 12);
    let second = s.geometry([0, 6], [0, 3], moved as u64, 0, plain, 12);
    s.record(flags, &[first, second], size)
}

fn put_leaning(s: &Scene, lean: f32) {
    let corners: [[f32; 3]; 6] = [[0.0, 0.0, 5.0], [1.0, 0.0, 5.0 + lean], [0.0, 1.0, 5.0 - 2.0 * lean], [2.0, 0.0, 6.0], [3.0, 0.0, 6.0 - lean], [2.0, 1.0, 6.0 + 0.5 * lean]];
    s.d.write(HIGH + 0x100, &corners.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
}

/// What rays find is the same whether a triangle's corners are kept or one word: where and what they hit, how many triangles there are, and which way each faces. So
/// it is when the structure is brought up to date, with its triangles turned another way. And the word takes a ninth.
#[test]
fn a_word_is_kept_of_each_triangle_where_its_readers_are_ours() {
    let seen = |words: bool| {
        let mut s = Scene::keeping(words)?;
        let (record, at) = leaning(&mut s, 0.25);
        // SAFETY: a record of the test's.
        unsafe { s.d.rec.build(&[record], &[at], &[0]) };
        s.top(&[(0.0, 1, at)]);
        let before = s.hits();
        put_leaning(&s, -0.75);
        // SAFETY: as above.
        unsafe { s.d.rec.build(&[record], &[at], &[1]) };
        s.top(&[(0.0, 1, at)]);
        let after = s.hits();
        assert_eq!(s.d.r.rays.counts.updated.load(Relaxed), 1, "brought up to date, not built anew");
        s.d.quiet();
        // (The program of the test reads either kind, so the rays do not say which it is: the first word does, a nought or how many geometries there are.)
        let gpu = s.d.gpu.clone();
        Some((before, after, s.d.r.rays.bytes_beside(2, 3), s.d.r.rays.kept(&gpu, at)[0]))
    };
    let (Some(corners), Some(words)) = (seen(false), seen(true)) else { return };
    assert_eq!((corners.2, words.2), (4 * 4 + 3 * 36, 4 * 5 + 3 * 4));
    assert_eq!((corners.3, words.3), (2, 0), "each keeps its own kind");
    assert_eq!((&corners.0, &corners.1), (&words.0, &words.1));
    // (That they were hit, and that the word says something: three ways, none of them another's.)
    let ways: Vec<_> = words.0[..3].iter().map(facing).collect();
    assert!(words.0[..3].iter().all(|h| h.all == 3) && ways.iter().all(|w| w[2].abs() > 0.5) && ways[0] != ways[1] && ways[1] != ways[2] && ways[0] != ways[2], "{:?}", words.0);
    assert!((facing(&words.0[0])[0] - facing(&words.1[0])[0]).abs() > 0.3, "turned with the structure");
    assert_eq!(words.0[3..], [MISS; 5]);
}

/// What is kept goes along with a structure's smaller copy, and is written anew where that is brought up to date, also of a geometry with rows of its own: the same
/// words as of one that is built from those corners. They are read from the pool and not found by rays: with Windows' software card rays miss such a copy, or
/// hit it where it was before, whoever makes it.
#[test]
fn what_is_kept_follows_a_smaller_copy_that_is_brought_up_to_date() {
    let Some(mut s) = Scene::keeping(true) else { return };
    let size = s.size_object(SIZES);
    let (record, at) = leaning_of(&mut s, 0.25, ALLOW_UPDATE | ALLOW_COMPACTION | 4, size);
    let gpu = s.d.gpu.clone();
    // (A look runs what was recorded.)
    let kept = |s: &mut Scene, at: u64, again: Option<u8>| {
        if let Some(again) = again {
            // SAFETY: a record of the test's.
            unsafe { s.d.rec.build(&[record], &[at], &[again]) };
        }
        s.top(&[(0.0, 1, at)]);
        s.hits();
        s.d.r.rays.kept(&gpu, at)
    };
    let first = kept(&mut s, at, Some(0));
    assert_eq!((first.len(), &first[..5]), (8, &[0, 2, 0, 2, 3][..]), "a nought, two geometries, where each begins, three triangles, a word for each");
    let bytes = s.d.memory(SIZES, 2)[0];
    let small = s.d.r.rays.take(bytes.into()).expect("memory for a smaller one");
    // SAFETY: as above.
    unsafe { s.d.rec.make_small(&[at], &[small]) };
    assert_eq!(kept(&mut s, small, None), first, "it goes along");
    put_leaning(&s, -0.75);
    let moved = kept(&mut s, small, Some(1));
    assert_eq!(s.d.r.rays.counts.updated.load(Relaxed), 1, "brought up to date, not built anew");
    // SAFETY: the record of the test's: how much memory its structure takes.
    let whole = unsafe { get::<u64>(record) };
    let other = s.d.r.rays.take(whole).expect("memory for another");
    assert_eq!(moved, kept(&mut s, other, Some(0)), "as of one that is built from these corners");
    assert!(moved[..5] == first[..5] && (5..8).all(|n| moved[n] != first[n]), "{first:x?} and {moved:x?}");
    s.d.quiet();
}

/// What is kept beside structures is said when the renderer is made, and stays so while it has any: another one in the same process that keeps the other kind, made and
/// used in between, changes nothing of what the first writes and reads.
#[test]
fn what_is_kept_of_triangles_never_changes_while_structures_are_there() {
    let (Some(mut words), Some(mut corners)) = (Scene::keeping(true), Scene::keeping(false)) else { return };
    let build = |s: &mut Scene| {
        let (record, at) = leaning(s, 0.25);
        // SAFETY: a record of the test's.
        unsafe { s.d.rec.build(&[record], &[at], &[0]) };
        at
    };
    let first = build(&mut words);
    let other = build(&mut corners);
    let second = build(&mut words);
    words.top(&[(0.0, 1, first), (8.0, 2, second)]);
    corners.top(&[(0.0, 1, other)]);
    let (by_word, by_corners) = (words.hits(), corners.hits());
    for n in 0..3 {
        assert_eq!(by_word[n], by_corners[n], "{n}");
        assert_eq!(Hit { what: by_corners[n].what, ..by_word[n + 4] }, by_corners[n], "{n}, the second of them");
    }
    assert!(by_corners[..3].iter().all(|h| h.all == 3 && facing(h)[2].abs() > 0.5));
    // (As above: what the rays find does not say which kind was written.)
    let begins = |s: &Scene, at: u64| s.d.r.rays.kept(&s.d.gpu, at)[0];
    assert_eq!([begins(&words, first), begins(&corners, other), begins(&words, second)], [0, 2, 0], "each renderer writes its own kind, whoever was made last");
    words.d.quiet();
    corners.d.quiet();
}

/// The same with the care AMD's driver wants, which changes nothing of what is hit.
#[test]
fn rays_hit_what_the_engine_described_on_a_card_of_amds() {
    use super::super::super::card::{Radeon, TEST_RADEON};
    TEST_RADEON.set(Some(Radeon::Rdna2));
    rays_hit_what_was_described(false);
}

/// And with what Intel's driver is spared.
#[test]
fn rays_hit_what_the_engine_described_on_a_card_of_intels() {
    use super::super::super::card::{Intel, TEST_INTEL};
    TEST_INTEL.set(Some(Intel::Other));
    rays_hit_what_was_described(false);
    TEST_INTEL.set(None);
}

/// Many structures at once, as at the entry to the world: built, their smaller sizes read, made smaller. What rays hit, the sizes, and in how many
/// lists all that went to the card.
fn many_at_once() -> Option<(Vec<Hit>, Vec<u32>, usize)> {
    const MANY: usize = 120;
    let mut s = Scene::new()?;
    let at = |i: usize| HIGH + 0x1000 + 36 * i as u64;
    let of = |s: &mut Scene, i: usize| {
        s.d.write(at(i), &corners(0.0, 3.0 + i as f32).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
        let one = s.geometry([0, 6], [0, 3], 0, 0, at(i), 12);
        let size = s.size_object(SIZES + 8 * i as u64);
        s.record(ALLOW_COMPACTION | 4, &[one], size)
    };
    let (records, places): (Vec<_>, Vec<_>) = (0..MANY).map(|i| of(&mut s, i)).unzip();
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&records, &places, &[0; MANY]) };
    let sizes = s.d.memory(SIZES, 2 * MANY);
    let small: Vec<u64> = sizes.chunks(2).map(|size| s.d.r.rays.take(u64::from(size[0])).expect("memory for a smaller one")).collect();
    // SAFETY: as above.
    unsafe { s.d.rec.make_small(&places, &small) };
    s.top(&std::array::from_fn::<_, 8, _>(|n| (2.0 * n as f32, n as u32, small[17 * n])));
    let hits = s.hits();
    s.d.quiet();
    assert_eq!(s.d.r.rays.counts.made_small.load(Relaxed), MANY as u64);
    let lists = s.d.ran.lock().unwrap().tokens.len();
    Some((hits, sizes, lists))
}

/// On all of Intel's cards such work goes on in lists of its own before one is too long for the driver; what comes of it is the same.
#[test]
fn many_structures_at_once_go_into_many_lists_on_intels_cards() {
    use super::super::super::card::{Intel, TEST_INTEL};
    let Some((hits, sizes, lists)) = many_at_once() else { return };
    assert!(hits.iter().enumerate().all(|(n, hit)| hit.far == 13.0 + 17.0 * n as f32 && hit.what == 10_000 * n as u32), "{hits:?}");
    assert!(sizes.chunks(2).all(|size| size[0] > 0 && size[1] == 0), "{sizes:?}");
    for card in [Intel::First, Intel::Other] {
        TEST_INTEL.set(Some(card));
        let cut = many_at_once();
        TEST_INTEL.set(None);
        let cut = cut.expect("as before");
        assert_eq!((&cut.0, &cut.1), (&hits, &sizes), "{card:?}");
        // (The builds are 480 units, the copies of their sizes 1200, making them smaller 480 more.)
        assert!((lists + 7..=lists + 24).contains(&cut.2), "{card:?}: {} lists, {lists} without", cut.2);
    }
}

#[test]
fn work_waits_by_itself_on_amds_and_intels_cards_alone() {
    use super::super::super::card::{Intel, Radeon, TEST_INTEL, TEST_RADEON};
    let waits = || Some(Scene::new()?.d.r.rays.waits());
    let Some(usual) = waits() else { return };
    assert!(!usual, "neither");
    for card in [Intel::First, Intel::Other] {
        TEST_INTEL.set(Some(card));
        assert_eq!(waits(), Some(true), "{card:?}");
    }
    TEST_INTEL.set(None);
    TEST_RADEON.set(Some(Radeon::Later));
    assert_eq!(waits(), Some(true));
    TEST_RADEON.set(None);
}

#[test]
fn work_waits_for_a_structure_that_is_not_built() {
    let Some(mut s) = Scene::new() else { return };
    s.d.r.rays.wait(true);
    let before = [7u32; 96];
    // Named and not built: the work is left out, what it would have written stays as it was.
    let unbuilt = s.d.r.rays.take(0x1000).unwrap();
    s.show(unbuilt);
    s.d.write(RESULTS, &before);
    // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
    unsafe { s.d.rec.dispatch([1, 1, 1], None) };
    assert_eq!(s.d.results(96), before);
    // With the rule off it runs, and hits nothing.
    s.d.r.rays.wait(false);
    assert_eq!(s.hits(), [MISS; 8]);
    // Built, though of nothing: it runs.
    s.d.r.rays.wait(true);
    s.d.write(RESULTS, &before);
    s.top(&[]);
    assert_eq!(s.hits(), [MISS; 8]);
}

/// Keeps what is said on this thread.
#[derive(Default)]
struct Heard(Mutex<Vec<String>>);

impl tracing::Subscriber for Heard {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        struct Text(String);
        impl tracing::field::Visit for Text {
            fn record_debug(&mut self, _: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0 += &format!("{value:?}");
            }
        }
        let mut text = Text(String::new());
        event.record(&mut text);
        self.0.lock().unwrap().push(text.0);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// What the sun's three programs trace is told of ([`super::super::super::suns_rays`]): in the log at the first dispatch, in the report the last one. What any other traces is not.
#[test]
fn what_the_suns_programs_trace_is_told_and_what_others_do_is_not() {
    for (hash, told) in [(TRACES, false), (0x7ec1_22fc_9eed_f367, true)] {
        let Some(mut s) = Scene::of(hash, None) else { return };
        let frames = |s: &Scene, n: u32| (0..n).for_each(|_| assert!(s.d.r.ends.frame(std::time::Instant::now(), |_| true)));
        let place = HIGH + 0x100;
        s.d.write(place, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
        let one = s.geometry([0, 6], [0, 3], 0, 0, place, 12);
        let (record, at) = s.record(ALLOW_UPDATE | 4, &[one], 0);
        // SAFETY: a record of the test's.
        unsafe { s.d.rec.build(&[record], &[at], &[0]) };
        frames(&s, 2);
        s.top(&[(0.0, 1, at), (2.0, 2, at)]);
        frames(&s, 3);
        let heard = Arc::new(Heard::default());
        tracing::subscriber::with_default(heard.clone(), || {
            assert_eq!(s.hits()[..2].iter().map(|hit| hit.far).collect::<Vec<_>>(), [15.0; 2], "it traces");
            s.hits();
        });
        let said: Vec<String> = heard.0.lock().unwrap().iter().filter(|said| said.contains("sun's rays")).cloned().collect();
        let report = super::super::super::suns_rays::suns().told(s.d.r.ends.all() + 1, &[]);
        if !told {
            assert_eq!((said.len(), &report[..]), (0, "nothing"));
            continue;
        }
        assert_eq!(said.len(), 1, "once, at the first of two: {said:?}");
        assert!(said[0].starts_with("PC renderer: the sun's rays for the first time, cs=7ec122fc9eedf367 in frame 5: ") && said[0].ends_with(", built in frame 2, 3 frames before"), "{said:?}");
        let all: Vec<&str> = report.split("in a list without marks, frame 5, 1 frames before this: table 0 place 1 has one of 2 instances at 0x").collect();
        assert!(all.len() == 3 && all[0] == "cs=7ec122fc9eedf367, given 2 times in all: ", "{report}");
        assert!(all[1].contains(" bytes, waited for, in an earlier submission, untouched since"), "the newest first; the first of the two closed the list with the build: {report}");
        assert!(all[2].contains(" bytes, waited for, in the same submission, untouched since"), "{report}");
        // Named and not built, where work does not wait for that: the program gets the empty one.
        let unbuilt = s.d.r.rays.take(0x1000).unwrap();
        s.d.r.rays.wait(false);
        s.show(unbuilt);
        assert_eq!(s.hits(), [MISS; 8]);
        let report = super::super::super::suns_rays::suns().told(9, &[]);
        assert!(report.contains("given 3 times in all: in a list without marks, frame 5, 4 frames before this: table 0 place 1 has the empty one of ours; in a list"), "{report}");
        s.d.quiet();
    }
}

/// The number a list has in the log stands with what was given in it, so that the one the card stood in is found.
#[test]
fn the_list_the_suns_programs_are_in_is_told_by_its_number_in_the_log() {
    use super::super::super::stood::tests::AS_IF;
    let (_, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    AS_IF.set(Some(0x1000));
    let made = Scene::of(0x7ec1_22fc_9eed_f367, Some(list));
    let Some(mut s) = made else { return AS_IF.set(None) };
    s.top(&[]);
    // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
    unsafe { s.d.rec.dispatch([1, 1, 1], None) };
    AS_IF.set(None);
    let report = |stood: &[u32]| super::super::super::suns_rays::suns().told(1, stood);
    assert!(report(&[]).contains(" in list 7, frame 0, 1 frames before this: "), "{}", report(&[]));
    assert!(report(&[7]).contains(" in list 7, WHICH THE CARD HAD BEGUN AND NOT FINISHED, frame 0, "), "{}", report(&[7]));
}

/// The report has what a structure was built with, and what became of its memory behind the dispatch.
#[test]
fn what_becomes_of_what_the_suns_programs_trace_is_told() {
    let Some(mut s) = Scene::of(0x7ec1_22fc_9eed_f367, None) else { return };
    let report = || super::super::super::suns_rays::suns().told(99, &[]).split("; in a list without marks, ").next().unwrap().to_owned();
    let ends = |what: &str| {
        let said = report();
        assert!(said.rsplit_once(" bytes, waited for, in the same submission, ").is_some_and(|(_, since)| since.starts_with(what)), "{what}: {said}");
    };
    let frame = |s: &Scene| assert!(s.d.r.ends.frame(std::time::Instant::now(), |_| true));
    let place = HIGH + 0x100;
    s.d.write(place, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    let one = s.geometry([0, 6], [0, 3], 0, 0, place, 12);
    let (record, at) = s.record(ALLOW_COMPACTION | ALLOW_UPDATE | 4, &[one], 0);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[record], &[at], &[0]) };
    s.top(&[(0.0, 1, at)]);
    // Into more memory than it takes, as the engine may have it. Of its own stretch, which it deals out by itself.
    const HAS: u64 = 0x2_0000;
    let (top, _) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    let to = s.d.r.rays.take_stretch(HAS).expect("a stretch");
    let traced = |s: &mut Scene| {
        // SAFETY: a record of the test's.
        unsafe { s.d.rec.build(&[top], &[to], &[]) };
        s.show(to);
        assert_eq!(s.hits()[0].far, 15.0, "it traces");
    };
    assert!(s.d.r.rays.piece(to, HAS));
    traced(&mut s);
    // SAFETY: what the test has written.
    let takes = unsafe { s.d.r.rays.sizes_of(top + 0x28) }[0];
    assert!(takes < HAS && report().contains(&format!("table 0 place 1 has one of 1 instances at {to:#x}, built in frame 0, 0 frames before, the first there, taking {takes:#x} of its {HAS:#x} bytes, waited for, ")), "{}", report());
    ends("untouched since");
    // The engine gives its piece back, and deals it out again.
    s.d.r.rays.given_back(to, "");
    ends("given back in frame ");
    assert!(!report().contains("dealt out"));
    assert!(s.d.r.rays.piece(to, 0x100));
    ends("given back in frame ");
    assert!(report().contains(", dealt out in frame "), "{}", report());
    // One of geometry is built there, or a smaller copy put there.
    for small in [false, true] {
        assert!(s.d.r.rays.piece(to, HAS));
        traced(&mut s);
        ends("untouched since");
        frame(&s);
        // SAFETY: records of the test's.
        unsafe { if small { s.d.rec.make_small(&[at], &[to]) } else { s.d.rec.build(&[record], &[to], &[0]) } };
        let over = format!("built over in frame {}", s.d.r.ends.all());
        ends(&over);
        // Brought up to date there it builds over nobody, and the book is not asked: there are hundreds of those in a frame.
        frame(&s);
        let updated = |s: &Scene| s.d.r.rays.counts.updated.load(Relaxed);
        let before = updated(&s);
        // SAFETY: as above.
        unsafe { s.d.rec.build(&[record], &[to], &[1]) };
        assert_eq!(updated(&s), before + 1, "it is an update");
        ends(&over);
    }
    // A piece of ours is dealt out again some frames after it was given back.
    let to = s.d.r.rays.take(HAS).expect("memory");
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[top], &[to], &[]) };
    s.show(to);
    s.hits();
    ends("untouched since");
    s.d.r.rays.given_back(to, "");
    (0..super::super::super::field::FRAMES).for_each(|_| s.d.r.rays.frame());
    assert!(!report().contains("dealt out"));
    while !report().contains(", dealt out in frame ") {
        assert!(s.d.r.rays.take(HAS).expect("memory") <= to, "it is dealt out by now: {}", report());
    }
    s.d.quiet();
}

/// What the builder is told of geometries with nothing to build, by a list that no card runs: one triangle or box each, at an address of ours.
#[test]
fn the_builder_is_told_of_no_corners_at_address_0() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = Scene::with(Some(list)) else { return };
    let (place, numbers) = (HIGH + 0x100, HIGH + 0x400);
    let bare = s.geometry([57, 6], [6, 0], 0, numbers, place, 12);
    let good = s.geometry([57, 6], [3, 3], 0, numbers, place, 12);
    let flat = s.geometry([0, 6], [0, 3], 0, 0, place, 0);
    // (Two boxes at one place, and none.)
    let (boxes, no_box) = ([1, 2, place, 0, 0, 0, 0], [1, 0, place, 24, 0, 0, 0]);
    let empty = s.geometry([57, 6], [0, 0], 0, 0, 0, 12);
    let (record, at) = s.record(ALLOW_UPDATE | 4, &[bare, good, flat, boxes, no_box, empty], 0);
    // SAFETY: a record of the test's.
    unsafe {
        s.d.rec.build(&[record], &[at], &[0]);
        s.d.rec.build(&[record], &[at], &[1]);
    }
    let builds: Vec<String> = all.lock().unwrap().iter().filter(|said| said.starts_with("build")).cloned().collect();
    let [numbers, place] = [numbers, place].map(|a| s.d.r.space.va(a));
    let point = s.d.r.rays.point.va;
    let none = format!("0 numbers at 0 of 3 corners at {point:x}");
    let geometries = format!("{none}, 3 numbers at {numbers:x} of 3 corners at {place:x}, {none}, 2 boxes at {place:x}, 1 boxes at {point:x}, {none}");
    assert_eq!(builds, [format!("build anew, {geometries}"), format!("build again, {geometries}")]);
}

/// A geometry the engine's record says triangles of and no corners, and one whose corners lie no byte apart: the structure is built without them, and
/// brought up to date. Rays hit the good one between them, whose corners are found; the log says what the others were.
#[test]
fn a_geometry_without_corners_leaves_the_others_as_they_are() {
    let Some(mut s) = Scene::new() else { return };
    let (place, numbers) = (HIGH + 0x100, HIGH + 0x400);
    let moved = |s: &Scene, z: f32| s.d.write(place, &corners(0.0, z).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    moved(&s, 5.0);
    s.d.write(numbers, &[1 << 16, 2 | 2 << 16, 1]);
    let bare = s.geometry([57, 6], [6, 0], 0, numbers, place, 12);
    let good = s.geometry([57, 6], [3, 3], 0, numbers, place, 12);
    let flat = s.geometry([0, 6], [0, 3], 0, 0, place, 0);
    let empty = s.geometry([57, 6], [0, 0], 0, 0, 0, 12);
    let (record, at) = s.record(ALLOW_UPDATE | 4, &[bare, good, flat, empty], 0);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[record], &[at], &[0]) };
    s.top(&[(0.0, 1, at)]);
    assert_eq!(s.hits()[..2], [hit(10100, 5.0, 1, 0.0), MISS]);
    moved(&s, 7.0);
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[record], &[at], &[1]) };
    s.top(&[(0.0, 1, at)]);
    assert_eq!(s.hits()[..2], [hit(10100, 7.0, 1, 0.0), MISS]);
    assert_eq!(s.d.r.rays.counts.updated.load(Relaxed), 1, "brought up to date, not built anew");
    // (Said of each once. What is built the same every frame would use up the lines of all others.)
    let mut whys: Vec<_> = std::mem::take(&mut *s.d.r.whys.lock().unwrap()).into_iter().collect();
    whys.sort();
    assert_eq!(whys, [("a geometry without corners is built of none".to_owned(), 2), ("a geometry without corners, as it was built before".to_owned(), 2)]);
    let line = s.d.r.rays.line();
    assert!(line.contains("; geometries with nothing to build: 2 by their records, 4 for want of corners, beside full ones in 2 structures;"), "{line}");
    s.d.quiet();
}

/// For the report on a lost card: what stands for constants nobody bound is named, and what lies among the structures.
#[test]
fn an_address_of_the_renderers_is_named() {
    let Some(s) = Scene::new() else { return };
    let r = &s.d.r;
    let (from, bytes) = (r.nothing.va, r.nothing.bytes);
    assert_eq!(r.what_is(from + 5).as_deref(), Some("0x5 bytes into what stands for constants and bytes nobody bound"));
    assert!([from - 1, from + bytes].into_iter().all(|va| r.what_is(va).is_none_or(|said| !said.contains("nobody bound"))));
    let at = r.rays.take(4096).expect("memory for a structure");
    assert!(r.what_is(at).is_some_and(|said| said.contains("bytes into the structures for rays")));
}

/// Structures of instances with none in them are counted among the others, for the report on a lost card and in the regular line.
#[test]
fn structures_of_no_instances_are_counted() {
    let Some(mut s) = Scene::new() else { return };
    assert_eq!(s.d.r.rays.with_none(), "; of 0 structures of instances 0 were built with none in them");
    let unbuilt = s.d.r.rays.take(4096).expect("memory for a structure");
    for some in [&[][..], &[(0.0, 1, unbuilt)], &[]] {
        s.top(some);
    }
    assert_eq!(s.hits(), [MISS; 8]);
    let said = "; of 3 structures of instances 2 were built with none in them";
    assert_eq!(s.d.r.rays.with_none(), said, "one with an instance that is left out is none of those");
    assert!(s.d.r.rays.line().contains(&format!("looked up{said}; at most in a frame")), "{}", s.d.r.rays.line());
    s.d.quiet();
}

/// What the log says of corners that are not counted: memory the card was not shown yet is memory, too.
#[test]
fn memory_is_there_before_the_card_sees_it() {
    let Some(s) = Scene::new() else { return };
    let ours = [0u32; 16];
    let at = ours.as_ptr() as u64;
    assert!(!s.d.r.space.backed(s.d.r.space.title_address(at), 12), "the card does not see it");
    assert_eq!([at, HIGH + 0x100, 0, 0x10].map(|at| s.d.r.is_there(at)), [true, true, false, false]);
}

/// A scene on a card that keeps the list of places itself.
fn kept_by_the_card(list: Option<ID3D12GraphicsCommandList7>) -> Option<Scene> {
    use super::super::super::card::{Intel, TEST_INTEL};
    use super::super::super::rays::TEST_PLACES;
    // (What else is recorded is as on a card of Intel's: that is what these tests hold.)
    TEST_INTEL.set(Some(Intel::Other));
    TEST_PLACES.set(true);
    let s = Scene::with(list);
    TEST_PLACES.set(false);
    TEST_INTEL.set(None);
    s.inspect(|s| assert!(s.d.r.rays.card_keeps()))
}

/// A structure and one of instances that names it, asked for in one call; then the structure is given back, and frames go by. What is recorded of it all. (The engine
/// asks for them in two calls, as far as anybody has seen.)
fn asked_for_in_one_call(mut s: Scene, all: &std::sync::Mutex<Vec<String>>) -> Vec<&'static str> {
    let ([record, top], [at, to]) = one_and_its_instances(&mut s);
    all.lock().unwrap().clear();
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&[record, top], &[at, to], &[]) };
    s.d.r.rays.given_back(at, "");
    for _ in 0..8 {
        // SAFETY: as above.
        unsafe { s.d.rec.strike_out() };
        s.d.r.frame();
    }
    kinds_in(all)
}

/// What was recorded, by its kind.
fn kinds_in(all: &std::sync::Mutex<Vec<String>>) -> Vec<&'static str> {
    let kinds = |said: &String| ["build", "barriers", "dispatch", "copy"].into_iter().find(|kind| said.starts_with(kind));
    all.lock().unwrap().iter().filter_map(kinds).collect()
}

/// The records of a structure and of one of instances that names it, and where they go.
fn one_and_its_instances(s: &mut Scene) -> ([usize; 2], [u64; 2]) {
    let geometry = s.geometry([57, 6], [3, 3], 0, HIGH + 0x400, HIGH + 0x100, 12);
    let (record, at) = s.record(4, &[geometry], 0);
    let mut words = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits).to_vec();
    words.extend([1 | 0xff << 24, 0, at as u32, (at >> 32) as u32]);
    s.d.write(INSTANCES, &words);
    let (top, to) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    ([record, top], [at, to])
}

/// A frame ends without a list to say in what was given back: it is said at the end of the next one that has one.
#[test]
fn what_goes_is_said_once_there_is_a_list_for_it() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = kept_by_the_card(Some(list)) else { return };
    let ([record, _], [at, _]) = one_and_its_instances(&mut s);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[record], &[at], &[]) };
    s.d.rec.segment();
    put(s.d.rec.block + block::LIST, 0usize);
    s.d.r.rays.given_back(at, "");
    (0..8).for_each(|_| s.d.r.frame());
    all.lock().unwrap().clear();
    NO_LIST.set(true);
    // SAFETY: the test's context.
    unsafe { s.d.rec.strike_out() };
    NO_LIST.set(false);
    assert_eq!((s.d.r.rays.goes(), kinds_in(&all)), (true, vec![]), "still to be said");
    // SAFETY: as above.
    unsafe { s.d.rec.strike_out() };
    assert!(!s.d.r.rays.goes() && kinds_in(&all).contains(&"dispatch"), "{:?}", kinds_in(&all));
}

/// The mark that work on structures is begun stands behind the barrier it waits at, for each kind of it: in front of it the card would write it while it still stands
/// at the work before.
#[test]
fn work_on_structures_is_noted_behind_its_barrier() {
    use super::super::super::stood;
    let Some(_alone) = Gpu::alone() else { return };
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = kept_by_the_card(Some(list)) else { return };
    let geometry = s.geometry([57, 6], [3, 3], 0, HIGH + 0x400, HIGH + 0x100, 12);
    let (record, at) = s.record(ALLOW_COMPACTION | 4, &[geometry], 0);
    let small = s.d.r.rays.take(4096).expect("memory for a smaller one");
    for what in ["built", "made smaller", "struck out"] {
        if what == "struck out" {
            // (No frame is over while a list from before it is open.)
            s.d.rec.segment();
            s.d.r.rays.given_back(at, "");
            (0..8).for_each(|_| s.d.r.frame());
        }
        // SAFETY: records of the test's, and its context.
        unsafe {
            assert!(s.d.rec.begin());
            stood::tests::as_if_marked(s.d.rec.open.as_mut().expect("a list"), 0x1000);
            all.lock().unwrap().clear();
            match what {
                "built" => s.d.rec.build(&[record], &[at], &[]),
                "made smaller" => s.d.rec.make_small(&[at], &[small]),
                _ => s.d.rec.strike_out(),
            }
        }
        let kinds = |said: &String| ["marks", "barriers", "build", "structure", "dispatch", "copy"].into_iter().find(|kind| said.starts_with(kind));
        let mut order: Vec<_> = all.lock().unwrap().iter().filter_map(kinds).collect();
        // (In front of builds there are two calls for the one wait, and the mark stands behind both.)
        order.dedup();
        assert!(order.len() > 2 && order[..2] == ["barriers", "marks"] && order[2] != "barriers", "{what}: {order:?}");
    }
}

/// On a card of Intel's each build in a list has a number of its own, and each row of our programs and copies has one, in front of what it is of; a list that goes
/// on with the rest begins anew. On any other card none of it is written.
#[test]
fn each_step_of_work_on_structures_is_noted_on_intels_cards_alone() {
    use super::super::super::card::{Intel, TEST_INTEL};
    use super::super::super::steps::Does;
    use super::super::super::stood::tests::{AS_IF, steps_of};
    let Some(_alone) = Gpu::alone() else { return };
    for card in [Some(Intel::First), Some(Intel::Second), None] {
        TEST_INTEL.set(card);
        AS_IF.set(Some(0x1000));
        let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
        let made = Scene::with(Some(list));
        let Some(mut s) = made else { return };
        // (The first of the two has triangles of 16-bit numbers and corners as they are, the second is brought up to date behind it.)
        let one = |s: &mut Scene, n: u64| s.geometry([57, 6], [3, 3], 0, HIGH + 0x400 + 16 * n, HIGH + 0x100 + 64 * n, 12);
        let [a, b, c] = std::array::from_fn(|n| one(&mut s, n as u64));
        let size = s.size_object(SIZES);
        let (first, at) = s.record(ALLOW_COMPACTION | 4, &[a, b], size);
        let (second, to) = s.record(ALLOW_UPDATE | 4, &[c], 0);
        // SAFETY: records of the test's.
        unsafe { s.d.rec.build(&[second], &[to], &[]) };
        s.d.rec.segment();
        all.lock().unwrap().clear();
        // SAFETY: as above.
        unsafe { s.d.rec.build(&[first, second], &[at, to], &[0, 1]) };
        let steps = steps_of(s.d.rec.open.as_ref().expect("a list"));
        // (Notes of the list's fourth number.)
        let is_note = |said: &String| said.starts_with("marks 100c=");
        let notes = all.lock().unwrap().iter().filter(|said| is_note(said)).count();
        TEST_INTEL.set(None);
        AS_IF.set(None);
        let Some(steps) = steps else {
            assert!(card.is_none() && notes == 0, "{card:?}: {notes} notes");
            continue;
        };
        let builds: Vec<_> = steps.iter().filter(|s| matches!(s.does, Does::Builds | Does::Updates)).map(|s| (s.does, s.commands, s.of)).collect();
        assert_eq!(builds, [(Does::Builds, 1, [2, 2]), (Does::Updates, 1, [1, 1])], "{card:?}: {steps:?}");
        assert!(steps[0].waited && steps.last().is_some_and(|last| last.does == Does::Sizes && last.waited), "{card:?}: {steps:?}");
        assert_eq!(steps.iter().find(|s| s.does == Does::Notes).map(|s| (s.commands, s.of)), Some((3, [3, 0])), "a row is one step: {steps:?}");
        assert_eq!(notes, steps.len(), "{card:?}: one number each");
        // Each stands right in front of the build it is of.
        let all = all.lock().unwrap();
        let in_front: Vec<bool> = (1..all.len()).filter(|&i| all[i].starts_with("build")).map(|i| is_note(&all[i - 1])).collect();
        assert_eq!(in_front, [true, true], "{card:?}: {all:?}");
    }
}

/// Where structures were built, in that order.
fn places_in(all: &std::sync::Mutex<Vec<String>>) -> Vec<u64> {
    let place = |said: &String| u64::from_str_radix(said.strip_prefix("its places: ")?.split(' ').next()?, 16).ok();
    all.lock().unwrap().iter().filter_map(place).collect()
}

/// What was recorded between the first build and the second.
fn between_builds(all: &std::sync::Mutex<Vec<String>>) -> Vec<String> {
    let said = all.lock().unwrap();
    let mut builds = said.iter().enumerate().filter(|(_, said)| said.starts_with("build ")).map(|(i, _)| i);
    let (one, other) = (builds.next().expect("a build"), builds.next().expect("a second"));
    said[one + 1..other].to_vec()
}

/// What the barriers of no texture and no buffer say in a call: who is waited for, who waits, what was done, and what will be.
fn for_all_memory(said: &str) -> Vec<[u32; 4]> {
    let groups = said.strip_prefix("barriers ").into_iter().flat_map(|all| all.split("D3D12_BARRIER_TYPE("));
    let of_all = groups.filter_map(|group| group.strip_prefix("0) ")?.split_once(": "));
    let words = of_all.flat_map(|(_, words)| words.split_whitespace().map(|word| u32::from_str_radix(word, 16).expect("a word")).collect::<Vec<_>>());
    words.collect::<Vec<_>>().chunks_exact(4).map(|b| b.try_into().expect("four words")).collect()
}

fn has(word: u32, bits: i32) -> bool {
    word & bits as u32 != 0
}

/// Whether a build reads behind this what builds before it wrote: a barrier for memory alone says nothing of structures. ("All" is not enough to make a build
/// wait: the specification's table of what it stands for leaves builds out.)
fn holds_structures(said: &str) -> bool {
    for_all_memory(said).iter().any(|b| {
        has(b[0], D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0)
            && has(b[1], D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0)
            && has(b[2], D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE.0)
            && has(b[3], D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ.0)
    })
}

/// Work of a list that waits around builds, by how it is written down; the stage it is, and what it does to memory a build shares with it.
const WORK: [(&str, D3D12_BARRIER_SYNC, [D3D12_BARRIER_ACCESS; 2]); 5] = [
    ("build ", D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE, [D3D12_BARRIER_ACCESS_UNORDERED_ACCESS; 2]),
    ("structure ", D3D12_BARRIER_SYNC_COPY_RAYTRACING_ACCELERATION_STRUCTURE, [D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE; 2]),
    // (How large its smaller copy gets, which the card writes with the build.)
    ("its size ", D3D12_BARRIER_SYNC_EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO, [D3D12_BARRIER_ACCESS_UNORDERED_ACCESS; 2]),
    ("dispatch ", D3D12_BARRIER_SYNC_COMPUTE_SHADING, [D3D12_BARRIER_ACCESS_UNORDERED_ACCESS; 2]),
    ("copy ", D3D12_BARRIER_SYNC_COPY, [D3D12_BARRIER_ACCESS_COPY_DEST, D3D12_BARRIER_ACCESS_COPY_SOURCE]),
];

/// Each place of a list where work waits for the work before it, and one of the two builds a structure, makes one smaller or tells a size: the two, and whether one barrier of all
/// between them names both, with what they do. (What has no barrier between runs beside each other, and all of it waits for all that ran before.)
fn waits_at_builds(all: &[String]) -> Vec<(&'static str, &'static str, bool)> {
    // (The barriers in front, and the kinds of work behind them.)
    let mut steps: Vec<(Vec<[u32; 4]>, Vec<usize>)> = vec![Default::default()];
    for said in all {
        if said.starts_with("barriers ") {
            if steps.last().is_some_and(|(_, work)| !work.is_empty()) {
                steps.push(Default::default());
            }
            steps.last_mut().expect("a step").0.extend(for_all_memory(said));
        } else if let Some(kind) = WORK.iter().position(|(name, ..)| said.starts_with(name)) {
            let work = &mut steps.last_mut().expect("a step").1;
            if !work.contains(&kind) {
                work.push(kind);
            }
        }
    }
    // (Every shading stage stands for the programs' own.)
    let names = |word: u32, stage: D3D12_BARRIER_SYNC| has(word, stage.0) || stage == D3D12_BARRIER_SYNC_COMPUTE_SHADING && has(word, D3D12_BARRIER_SYNC_ALL_SHADING.0);
    let mut found = Vec::new();
    for two in steps.windows(2) {
        let (before, (between, now)) = (&two[0].1, &two[1]);
        for (one, other) in before.iter().flat_map(|one| now.iter().map(move |other| (*one, *other))).filter(|&(one, other)| one < 3 || other < 3) {
            let (one, other) = (WORK[one], WORK[other]);
            let named = between.iter().any(|b| names(b[0], one.1) && names(b[1], other.1) && has(b[2], one.2[0].0) && has(b[3], other.2[1].0));
            found.push((one.0.trim_end(), other.0.trim_end(), named));
        }
    }
    found
}

/// What is recorded of builds of both kinds, of smaller copies and of what comes behind them, on a card of AMD's or Intel's or another, and with the waits that
/// name builds or without.
fn recorded_around_builds(amds: Option<super::super::super::card::Radeon>, intels: Option<super::super::super::card::Intel>, named: bool) -> Option<Vec<String>> {
    use super::super::super::card::{TEST_INTEL, TEST_RADEON};
    use super::super::super::rays::TEST_NAMED;
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    TEST_RADEON.set(amds);
    TEST_INTEL.set(intels);
    TEST_NAMED.set(Some(named));
    let done = Scene::with(Some(list)).map(|mut s| {
        let ([_, top], [_, to]) = one_and_its_instances(&mut s);
        let size = s.size_object(SIZES);
        let of = |s: &mut Scene, n: u64| {
            let geometry = s.geometry([57, 6], [3, 3], 0, HIGH + 0x400, HIGH + 0x100 + 64 * n, 12);
            s.record(ALLOW_COMPACTION | 4, &[geometry], size)
        };
        let (mut records, mut places): (Vec<_>, Vec<_>) = (0..6).map(|n| of(&mut s, n)).unzip();
        let (plain, at) = (records[5], places[5]);
        let small = [(); 2].map(|()| s.d.r.rays.take(4096).expect("memory for a smaller one"));
        all.lock().unwrap().clear();
        // SAFETY: records of the test's. (Structures and instances in one call, one of them made smaller, the instances once more, and a structure behind them.
        // Then a program of the title's in front of a smaller copy and in front of a batch: nothing but the wait in front of those holds it. Behind a batch of ours
        // stands a wait that names the next one already.)
        unsafe {
            records.push(top);
            places.push(to);
            s.d.rec.build(&records, &places, &[]);
            s.d.rec.make_small(&places[..1], &small[..1]);
            s.d.rec.build(&[top], &[to], &[]);
            s.d.rec.build(&[plain], &[at], &[]);
            s.show(to);
            s.d.rec.dispatch([1, 1, 1], None);
            s.d.rec.make_small(&places[1..2], &small[1..]);
            s.d.rec.dispatch([1, 1, 1], None);
            s.d.rec.build(&[plain], &[at], &[]);
        }
        all.lock().unwrap().clone()
    });
    TEST_RADEON.set(None);
    TEST_INTEL.set(None);
    TEST_NAMED.set(None);
    done
}

/// What a build waits for, and what waits for a build, is named in the wait between them, with the memory builds work in: on every card, and where RX 6000 cards
/// have a few at once. (The builds as the renderer starts: `the_waits_around_builds_at_the_start_name_them`.)
#[test]
fn every_wait_around_builds_names_them() {
    use super::super::super::card::{Intel, Radeon};
    for (amds, intels) in [(None, None), (Some(Radeon::Rdna2), None), (None, Some(Intel::Other))] {
        let Some(all) = recorded_around_builds(amds, intels, true) else { return };
        let found = waits_at_builds(&all);
        let unnamed: Vec<_> = found.iter().filter(|(.., named)| !named).collect();
        assert!(unnamed.is_empty(), "{amds:?} {intels:?}: {} of {} waits do not name both: {unnamed:?}", unnamed.len(), found.len());
        // (Of each kind there is one at least: the test has looked at something.)
        let kinds: std::collections::HashSet<_> = found.iter().map(|&(one, other, _)| (one, other)).collect();
        let builds = [("build", "copy"), ("copy", "build"), ("build", "dispatch"), ("dispatch", "build"), ("build", "build"), ("its size", "copy")];
        for pair in builds.into_iter().chain([("build", "structure"), ("dispatch", "structure"), ("structure", "dispatch")]) {
            assert!(kinds.contains(&pair), "{pair:?} is not in {found:?}");
        }
        // As it was, "all" stood for the builds: nothing that builds was named as what waits.
        let Some(all) = recorded_around_builds(amds, intels, false) else { return };
        let (found, builds) = (waits_at_builds(&all), |name: &str| matches!(name, "build" | "structure"));
        assert!(found.iter().any(|(_, other, _)| builds(other)) && !found.iter().any(|&(_, other, named)| builds(other) && named), "{found:?}");
    }
}

/// With a build the card writes how large the structure's smaller copy gets, and a copy takes that to where the engine's processor reads it. That copy waits for the
/// stage that writes such sizes, by its own name: the specification has one for it, which its table of what "all" stands for leaves out, and does not say whether
/// "build" holds it where the size is asked for with the build. A copy that came too early would hand the engine whatever lay there before.
#[test]
fn the_copy_of_a_size_waits_for_the_stage_that_writes_it() {
    for named in [true, false] {
        let Some(all) = recorded_around_builds(None, None, named) else { return };
        let found: Vec<bool> = waits_at_builds(&all).into_iter().filter(|&(one, other, _)| (one, other) == ("its size", "copy")).map(|(.., named)| named).collect();
        assert!(!found.is_empty(), "no size is copied: the test has looked at nothing");
        assert!(found.iter().all(|&one| one == named), "waits that name it, with the switch at {named}: {found:?}");
    }
}

/// Behind the last of those copies stands a wait at once, for all memory and for structures: the next batch works in the memory the sizes are copied from.
#[test]
fn a_wait_stands_right_behind_the_copies_of_sizes() {
    use super::super::super::card::{Intel, Radeon};
    const WAIT: [[u32; 4]; 2] = [[1, 1, 0, 0], [0x0180_0000, 1, 0xc000, 0xc000]];
    for (amds, intels) in [(None, None), (Some(Radeon::Rdna2), None), (None, Some(Intel::Other))] {
        for named in [true, false] {
            let Some(all) = recorded_around_builds(amds, intels, named) else { return };
            // (A size has eight bytes, and nothing else that is copied here has.)
            let of_size = |said: &String| said.starts_with("copy ") && said.ends_with(" 8");
            let next = |i: usize| all[i + 1..].iter().find(|said| said.starts_with("barriers ") || WORK.iter().any(|(name, ..)| said.starts_with(name)));
            let behind: Vec<&String> = (0..all.len()).filter(|&i| of_size(&all[i])).filter_map(next).filter(|said| !of_size(said)).collect();
            assert!(!behind.is_empty(), "{amds:?} {intels:?}: no size is copied: the test has looked at nothing");
            for said in behind {
                assert!(WAIT.iter().all(|wait| for_all_memory(said).contains(wait)), "{amds:?} {intels:?}, named {named}: {said}");
            }
        }
    }
}

/// Without the waits that name builds there is what there was: the same work behind the same waits, and none of them names a build as what has to wait. With them
/// not one of the others is missing.
#[test]
fn the_waits_around_builds_go_by_the_switch() {
    use super::super::super::rays::{AFTER, BEFORE, BETWEEN};
    let words = |b: &D3D12_GLOBAL_BARRIER| [b.SyncBefore.0, b.SyncAfter.0, b.AccessBefore.0, b.AccessAfter.0].map(|word| word as u32);
    let three = [BEFORE, BETWEEN, AFTER].map(|b| words(&b));
    let radeon = Some(super::super::super::card::Radeon::Rdna2);
    let (Some(with), Some(without)) = (recorded_around_builds(radeon, None, true), recorded_around_builds(radeon, None, false)) else { return };
    // (Each step by its kind, and for a wait what it says; where it is one of the three, which. A call with nothing but such a one is none of the old ones.)
    let steps = |all: &[String], kept: bool| -> Vec<(String, Vec<[u32; 4]>)> {
        let kind = |said: &String| said.split(' ').next().unwrap_or_default().to_owned();
        let all = all.iter().map(|said| (kind(said), for_all_memory(said)));
        let all = all.map(|(kind, waits)| (kind, waits.iter().copied().filter(|b| kept || !three.contains(b)).collect::<Vec<_>>(), waits.len()));
        all.filter(|(_, kept, were)| !kept.is_empty() || *were == 0).map(|(kind, kept, _)| (kind, kept)).collect()
    };
    assert_eq!(steps(&with, false), steps(&without, true));
    let named = |all: &[String]| three.map(|b| all.iter().flat_map(|said| for_all_memory(said)).filter(|one| *one == b).count());
    assert_eq!(named(&without), [0; 3]);
    assert!(named(&with).iter().all(|&many| many != 0), "{:?}", named(&with));
    // (Behind a smaller copy stands the one that names every shader and copies, not the one between two builds.)
    for (i, _) in with.iter().enumerate().filter(|(_, said)| said.starts_with("structure ")) {
        let next = with[i..].iter().find(|said| said.starts_with("barriers ")).expect("a wait behind it");
        assert!(for_all_memory(next).contains(&three[2]), "behind a smaller copy: {next}");
    }
    let build = D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0;
    let a_build_waits = |all: &[String]| all.iter().flat_map(|said| for_all_memory(said)).any(|b| has(b[1], build));
    assert!(a_build_waits(&with) && !a_build_waits(&without));
}

/// A batch of more builds than a list of Intel's cards gets goes on in the next list: there the wait that names builds stands once more, in front of the tracker's.
/// The same for smaller copies. Without that wait there is what there was.
#[test]
fn a_batch_that_is_cut_names_its_builds_again() {
    use super::super::super::card::{Intel, TEST_INTEL};
    use super::super::super::rays::{BEFORE, TEST_NAMED};
    const MANY: usize = 70;
    let recorded = |named: bool| {
        let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
        TEST_INTEL.set(Some(Intel::Other));
        TEST_NAMED.set(Some(named));
        let done = Scene::with(Some(list)).map(|mut s| {
            let of = |s: &mut Scene, n: usize| {
                let geometry = s.geometry([0, 6], [0, 3], 0, 0, HIGH + 0x1000 + 36 * n as u64, 12);
                s.record(ALLOW_COMPACTION | 4, &[geometry], 0)
            };
            let (records, places): (Vec<_>, Vec<_>) = (0..MANY).map(|n| of(&mut s, n)).unzip();
            let small: Vec<_> = (0..MANY).map(|_| s.d.r.rays.take(4096).expect("memory for a smaller one")).collect();
            all.lock().unwrap().clear();
            // SAFETY: records of the test's.
            unsafe { s.d.rec.build(&records, &places, &[]) };
            let built = std::mem::take(&mut *all.lock().unwrap());
            s.d.rec.segment();
            all.lock().unwrap().clear();
            // SAFETY: as above.
            unsafe { s.d.rec.make_small(&places, &small) };
            [built, std::mem::take(&mut *all.lock().unwrap())]
        });
        TEST_INTEL.set(None);
        TEST_NAMED.set(None);
        done
    };
    let (Some(with), Some(without)) = (recorded(true), recorded(false)) else { return };
    let before = [BEFORE.SyncBefore.0, BEFORE.SyncAfter.0, BEFORE.AccessBefore.0, BEFORE.AccessAfter.0].map(|word| word as u32);
    let all = [D3D12_BARRIER_SYNC_ALL.0, D3D12_BARRIER_SYNC_ALL.0, 0, 0].map(|word| word as u32);
    for (n, what) in ["build ", "structure "].into_iter().enumerate() {
        // (What is waited for between two of them, where anything is: nothing but a cut has waits there.)
        let cuts = |said: &[String]| {
            let of = |said: &String| said.starts_with(what);
            let (from, to) = (said.iter().position(of).expect("a first"), said.iter().rposition(of).expect("a last"));
            assert_eq!(said[from..=to].iter().filter(|said| of(said)).count(), MANY, "{what}");
            let between = said[from..=to].split(of).map(|all| all.iter().filter(|said| said.starts_with("barriers ")).flat_map(|said| for_all_memory(said)).collect::<Vec<_>>());
            between.filter(|waits| !waits.is_empty()).collect::<Vec<_>>()
        };
        // (The tracker's stands at the end of the one list and at the head of the next.)
        assert_eq!(cuts(&without[n]), [vec![all, all]], "{what}: cut once");
        assert_eq!(cuts(&with[n]), [vec![all, before, all]], "{what}");
    }
}

/// A structure nobody has built yet, asked for behind the instances that name it: it is built in front of them all the same, and they wait until it is.
fn built_in_front_of_its_instances(mut s: Scene, all: &std::sync::Mutex<Vec<String>>) {
    let ([record, top], [at, to]) = one_and_its_instances(&mut s);
    all.lock().unwrap().clear();
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&[top, record], &[to, at], &[]) };
    assert_eq!(places_in(all), [at, to], "what is named, and then who names it");
    assert!(between_builds(all).iter().any(|said| holds_structures(said)), "{:?}", between_builds(all));
    assert_eq!(s.d.r.rays.counts.both_kinds.load(Relaxed), 1);
}

#[test]
fn a_structure_asked_for_behind_instances_is_built_in_front_of_them() {
    super::super::super::rays::TEST_NAMED.set(Some(true));
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(s) = kept_by_the_card(Some(list)) else { return };
    built_in_front_of_its_instances(s, all);
}

/// Structures of one call are built beside each other, also where the call asks for instances between them: those alone wait.
#[test]
fn structures_of_one_call_are_built_beside_each_other() {
    for with_instances in [false, true] {
        let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
        let Some(mut s) = Scene::with(Some(list)) else { return };
        let ([record, top], [at, to]) = one_and_its_instances(&mut s);
        let geometry = s.geometry([57, 6], [3, 3], 0, HIGH + 0x400, HIGH + 0x100, 12);
        let (second, beside) = s.record(4, &[geometry], 0);
        all.lock().unwrap().clear();
        // SAFETY: records of the test's.
        match with_instances {
            false => unsafe { s.d.rec.build(&[record, second], &[at, beside], &[]) },
            true => unsafe { s.d.rec.build(&[record, top, second], &[at, to, beside], &[]) },
        }
        assert_eq!(places_in(all), [at, beside, to][..2 + usize::from(with_instances)]);
        assert!(!between_builds(all).iter().any(|said| said.starts_with("barriers")), "{:?}", between_builds(all));
        assert_eq!(s.d.r.rays.counts.both_kinds.load(Relaxed), u64::from(with_instances));
        assert!(s.d.r.rays.line().contains(&format!("), {} calls for both kinds at once, ", u8::from(with_instances))), "{}", s.d.r.rays.line());
    }
}

/// Where the card says itself which structures are there, instances are looked up once it has said so of what is built in the same call.
#[test]
fn instances_wait_for_a_structure_of_the_same_call() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(s) = kept_by_the_card(Some(list)) else { return };
    let mut order = asked_for_in_one_call(s, &all);
    let dispatches = order.iter().filter(|&&kind| kind == "dispatch").count();
    order.dedup();
    let from = order.iter().position(|&kind| kind == "build").expect("a build");
    // (The place of the structure is written, the instances are looked up and counted, and then the second is built.)
    let wanted = ["build", "barriers", "dispatch", "barriers", "dispatch", "barriers", "copy", "barriers", "build"];
    assert_eq!(order[from..].iter().take(9).copied().collect::<Vec<_>>(), wanted, "{order:?}");
    // (The instances' own, what is said behind either build, and what takes the first one's word away in the end.)
    assert_eq!(dispatches, 4, "{order:?}");
}

/// Where the processor keeps that list a structure and the instances that name it are built one behind the other as well, whichever is asked for first,
/// and no program is recorded for the list.
#[test]
fn instances_and_a_structure_of_one_call_are_not_built_beside_each_other() {
    super::super::super::rays::TEST_NAMED.set(Some(true));
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(s) = Scene::with(Some(list)).filter(|_| super::super::super::rays::tests::nobody_asked()) else { return };
    assert!(!s.d.r.rays.card_keeps());
    let mut order = asked_for_in_one_call(s, &all);
    order.dedup();
    // (What is kept beside the structure is written and it is built; then the instances are looked up and counted, and theirs is built.)
    let wanted = ["barriers", "dispatch", "build", "barriers", "dispatch", "barriers", "copy", "barriers", "build", "barriers"];
    assert_eq!(order, wanted);

    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(s) = Scene::with(Some(list)) else { return };
    built_in_front_of_its_instances(s, all);
}

/// What it costs that the card itself says which structures are there: beside so many builds in one call, and for the thread that records.
#[test]
#[ignore = "takes its time, for its numbers"]
fn what_it_costs_that_the_card_says_what_is_built() {
    use super::super::super::testgpu::committed;
    const MOST: usize = 4096;
    let Some(mut s) = kept_by_the_card(None) else { return };
    let gpu = s.d.gpu.clone();
    let (place, numbers) = (HIGH + 0x100, HIGH + 0x400);
    s.d.write(place, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    s.d.write(numbers, &[1 << 16, 2, 1 | 2 << 16].repeat(50));
    let geometry = s.geometry([57, 6], [300, 65536], 0, numbers, place, 12);
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 12 * MOST as u64, D3D12_RESOURCE_FLAG_NONE);
    // (Entries far behind all that is taken here.)
    let says: Vec<[u32; 3]> = (0..MOST as u32).map(|i| [super::super::super::rays::ENTRIES - 1 - i, super::super::super::rays::NOWHERE, i % 2 * 77 + super::super::super::rays::NOWHERE * (1 - i % 2)]).collect();
    gpu.write_buffer(&from, 0, &says.iter().flatten().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    let answers = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 16, D3D12_RESOURCE_FLAG_NONE);
    // SAFETY: plain creations and questions.
    let (heap, rate) = unsafe {
        let mut heap: Option<ID3D12QueryHeap> = None;
        gpu.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut heap).unwrap();
        (heap.unwrap(), gpu.queue.GetTimestampFrequency().unwrap() as f64)
    };
    let micros = |f: &mut dyn FnMut()| {
        // SAFETY: lists of the test's own, run to their ends one after the other.
        gpu.run(|l| unsafe { l.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0) });
        f();
        // SAFETY: as above.
        gpu.run(|l| unsafe {
            l.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            l.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &answers, 0);
        });
        let at = gpu.read_buffer(&answers, 0, 16);
        let [a, b] = [0, 8].map(|n| u64::from_le_bytes(at[n..n + 8].try_into().unwrap()));
        (b - a) as f64 * 1e6 / rate
    };
    // The card alone, inside one list: two barriers, and the same with so many entries written between them.
    let inside = |many: usize| {
        gpu.run(|l| {
            // SAFETY: as above; a program of ours over a buffer of the test's.
            unsafe {
                super::super::super::rays::barrier(l);
                l.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                super::super::super::rays::barrier(l);
                if many != 0 {
                    s.d.r.rays.say(l, from.GetGPUVirtualAddress(), many as u32).unwrap();
                }
                super::super::super::rays::barrier(l);
                l.EndQuery(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                l.ResolveQueryData(&heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &answers, 0);
            }
        });
        let at = gpu.read_buffer(&answers, 0, 16);
        let [a, b] = [0, 8].map(|n| u64::from_le_bytes(at[n..n + 8].try_into().unwrap()));
        (b - a) as f64 * 1e6 / rate
    };
    let middle = |mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        all[all.len() / 2]
    };
    for many in [0, 5, 57, 400, MOST] {
        println!("{many} entries between two barriers: {:.1} us on the card", middle((0..21).map(|_| inside(many)).collect()));
    }
    for many in [57usize, 400] {
        let all: Vec<(usize, u64)> = (0..many).map(|_| s.record(4, &[geometry], 0)).collect();
        let (records, ats): (Vec<usize>, Vec<u64>) = all.into_iter().unzip();
        let (mut card, mut thread) = (Vec::new(), Vec::new());
        for _ in 0..11 {
            card.push(micros(&mut || {
                let began = std::time::Instant::now();
                // SAFETY: records of the test's.
                unsafe { s.d.rec.build(&records, &ats, &vec![0; many]) };
                thread.push(began.elapsed().as_secs_f64() * 1e6);
                s.d.rec.end();
            }));
        }
        println!("{many} structures of 100 triangles in one call: {:.0} us on the card and between lists, {:.0} us to record", middle(card), middle(thread));
    }
    let sorted: Vec<[u32; 3]> = (0..400).map(|i| [i * 7, i, u32::MAX]).collect();
    let began = std::time::Instant::now();
    (0..1000).for_each(|_| _ = std::hint::black_box(super::super::super::rays::in_no_order(sorted.clone())));
    println!("the last word on each of 400: {:.1} us", began.elapsed().as_secs_f64() * 1e3);
}

/// The card itself counts the instances with nothing in them, and says why; so does the report on a card that is lost, or that no list comes back from.
#[test]
fn instances_with_nothing_in_them_are_counted() {
    let Some(mut s) = Scene::new() else { return };
    s.d.write(HIGH + 0x100, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    let geometry = s.geometry([0, 6], [0, 3], 0, 0, HIGH + 0x100, 12);
    let (record, at) = s.record(4, &[geometry], 0);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[record], &[at], &[]) };
    let taken = s.d.r.rays.take(4096).expect("memory for a structure");
    s.top(&[(0.0, 1, taken), (0.0, 2, at), (0.0, 3, 0)]);
    assert_eq!((s.hits()[0], s.d.r.rays.left_out()), (hit(20000, 5.0, 1, 0.0), [1, 1, 0, 0, 3]), "two of nothing, and the one behind them is hit");
    s.top(&[(0.0, 1, taken), (f32::INFINITY, 2, at), (0.0, 3, 0x10_0000), (0.0, 4, at)]);
    assert_eq!((s.hits()[0], s.d.r.rays.left_out()), (hit(40000, 5.0, 1, 0.0), [1, 2, 1, 1, 7]));
    let line = s.d.r.rays.line();
    assert!(line.contains("; instances with nothing in them: 1 name no structure, 2 one that is not built, 1 one that is not ours, 1 lie nowhere, of 7 looked up;"), "{line}");
    let told = super::super::super::crash::told(&s.d.gpu.device);
    // (Of a card that is lost, or that nothing comes back from; and of one that stands still for half a minute and is there.)
    for told in [told, crate::render::how_far()] {
        assert!(told.contains("; instances with nothing in them: 1 name no structure, 2 one that is not built, 1 one that is not ours, 1 lie nowhere, of 7 looked up"), "{told}");
    }
}

/// The counts are on their way before anything is built of the instances they are of, and no build runs beside the copy: a card that stops at that very build has
/// told them.
#[test]
fn the_instances_are_counted_before_anything_is_built_of_them() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = Scene::with(Some(list)) else { return };
    all.lock().unwrap().clear();
    s.top(&[(0.0, 1, 0)]);
    let kinds = |said: &String| ["build", "barriers", "dispatch", "copy"].into_iter().find(|kind| said.starts_with(kind));
    let mut order: Vec<&str> = all.lock().unwrap().iter().filter_map(kinds).collect();
    order.dedup();
    let from = order.iter().position(|&kind| kind == "dispatch").expect("the program that looks them up");
    assert_eq!(order[from..].iter().take(5).copied().collect::<Vec<_>>(), ["dispatch", "barriers", "copy", "barriers", "build"], "{order:?}");
}

/// Which way a program goes that traces nothing: a lost card's log is to say it.
#[test]
fn rays_without_a_structure_named_for_them_are_counted() {
    let Some(mut s) = Scene::new() else { return };
    let said = |s: &Scene| s.d.r.rays.line().split([',', ';']).find_map(|part| part.trim().strip_suffix(" times none was named").map(str::to_owned));
    s.top(&[]);
    assert_eq!((s.hits(), said(&s).as_deref()), (vec![MISS; 8], Some("0")), "one is named, with nothing in it");
    s.d.bind(0, 3, 0);
    s.d.raise(engine::DISPATCH_MASK);
    assert_eq!((s.hits(), said(&s).as_deref()), (vec![MISS; 8], Some("1")));
}

/// An address goes from one structure to the next, and a view of the first may still name it: rays are traced through structures of instances alone.
#[test]
fn rays_go_through_no_structure_of_geometry() {
    let Some(mut s) = Scene::new() else { return };
    let place = HIGH + 0x100;
    s.d.write(place, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    let one = s.geometry([0, 6], [0, 3], 0, 0, place, 12);
    let (record, at) = s.record(4, &[one], 0);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[record], &[at], &[0]) };
    s.top(&[(0.0, 1, at)]);
    assert_eq!(s.hits()[0].far, 15.0);
    assert!(s.d.r.rays.at(at).is_some_and(|(_, built)| built.is_some()) && !s.d.r.rays.traceable(at));
    s.d.r.rays.wait(false);
    s.show(at);
    assert_eq!((s.hits(), s.d.r.rays.counts.early.load(Relaxed)), (vec![MISS; 8], 1));
    // Where work waits for its structure this one is none.
    s.d.r.rays.wait(true);
    let before = [7u32; 96];
    s.d.write(RESULTS, &before);
    s.show(at);
    s.hits();
    assert_eq!(s.d.results(96), before, "it was left out");
    let whys = std::mem::take(&mut *s.d.r.whys.lock().unwrap());
    assert_eq!(whys.values().sum::<u64>(), 1, "and that alone");
    s.d.r.rays.wait(false);
    s.d.quiet();
}

fn rays_hit_what_was_described(words: bool) {
    let Some(mut s) = Scene::keeping(words) else { return };
    s.d.r.rays.wait(false);
    // Nothing is shown, and then something nobody built: rays hit nothing.
    assert_eq!(s.hits(), [MISS; 8]);
    let unbuilt = s.d.r.rays.take(4096).expect("memory for a structure");
    s.show(unbuilt);
    assert_eq!((s.hits(), s.d.r.rays.counts.early.load(Relaxed)), (vec![MISS; 8], 1));
    s.d.quiet();
    let floats = |c: &[[f32; 3]]| c.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();

    // Plain: two triangles in one geometry, and one in another, moved by a transform of the record's (3 to the right and 1 away).
    let (plain, numbers) = (HIGH + 0x100, HIGH + 0x400);
    s.d.write(plain, &floats(&[corners(0.0, 5.0), corners(2.0, 6.0)].concat()));
    s.d.write(numbers, &[1 << 16, 2 | 3 << 16, 4 | 5 << 16]);
    let moved = s.d.m.of([1.0f32, 0.0, 0.0, 4.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    let first = s.geometry([57, 6], [6, 6], 0, numbers, plain, 12);
    let second = s.geometry([0, 6], [0, 3], moved as u64, 0, plain, 12);
    let flags = ALLOW_UPDATE | ALLOW_COMPACTION | 4;
    let size = s.size_object(SIZES);
    s.d.write(SIZES, &[77, 77]);
    let (a, a_at) = s.record(flags, &[first, second], size);
    // The console's: small corners behind their head (z, y, x in steps), triangles packed in two blocks.
    let small = HIGH + 0x800;
    let head = [1.0f32.to_bits(), 0, (-1f32).to_bits(), 0, 0.5f32.to_bits(), 0.25f32.to_bits(), 1f32.to_bits(), 0];
    let one = |[x, y, z]: [f32; 3]| {
        let n = [((z - 1.0) / 0.5) as u32, (y / 0.25) as u32, (x + 1.0) as u32];
        [n[0] << 8 | n[1] & 0xff, n[2] << 16 | n[1] >> 8]
    };
    s.d.write(small, &head);
    let own: Vec<u32> = [corners(0.0, 3.0), corners(1.0, 4.0)].concat().into_iter().flat_map(one).collect();
    s.d.write(small + 32, &own);
    let packed = HIGH + 0xc04;
    // Two blocks: the numbers of the first begin at 1, those of the second at 4. Triangle 0 from the second, 1 from the first.
    let blocks = [2, 2, 9, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14];
    s.d.write(packed, &blocks);
    s.d.write(packed + 52, &[7, 1 | 2 << 16, 3 | 4 << 16, 5]);
    let own = s.geometry([53, 16], [6, 6], 0, packed, small + 32, 8);
    let (b, b_at) = s.record(4, &[own], 0);
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&[a, b], &[a_at, b_at], &[0, 0]) };
    s.top(&[(0.0, 1, a_at), (8.0, 2, b_at), (12.0, 3, 0)]);
    let want = [
        hit(10000, 5.0, 3, 0.0),
        hit(10001, 6.0, 3, 2.0),
        // (What is kept is where it lies in its structure: moved by the geometry's transform, not by the instance's.)
        hit(10100, 6.0, 3, 4.0),
        MISS,
        Hit { corners: corners(0.0, 3.0), ..hit(20001, 3.0, 2, 0.0) },
        MISS,
        MISS,
        MISS,
    ];
    // Numbers of the packed ones: block 0 from 1 on: 1, 2, 3 (of 0-based corners 1, 2, 3); block 1 from 4 on.
    let got = s.hits();
    assert_eq!(got[..4], want[..4]);
    assert!(got[4].what / 10000 == 2 && got[4].all == 2, "{:?}", got[4]);
    assert_eq!(got[5..], want[5..]);
    // SAFETY: a program of the test's.
    assert_eq!(unsafe { get::<usize>(s.program + 0x120) }, 1);

    // Its smaller size is where the engine reads it, for the one that can be.
    let size = s.d.memory(SIZES, 2);
    // SAFETY: the record of the test's.
    let whole = unsafe { get::<u64>(a) };
    assert!(size[1] == 0 && size[0] > 0x40 && u64::from(size[0]) <= whole, "{size:?} of {whole}");

    // Moved corners: brought up to date.
    s.d.write(plain, &floats(&corners(0.0, 7.5)));
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[a_at], &[1]) };
    s.top(&[(0.0, 1, a_at)]);
    let got = s.hits();
    assert_eq!((got[0], got[1], got[2]), (hit(10000, 7.5, 3, 0.0), want[1], hit(10100, 8.5, 3, 4.0)));

    // Made smaller; the first one goes. It can still be brought up to date.
    let small = s.d.r.rays.take(size[0].into()).unwrap();
    // SAFETY: as above.
    unsafe { s.d.rec.make_small(&[a_at], &[small]) };
    s.top(&[(0.0, 4, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (hit(40000, 7.5, 3, 0.0), Hit { what: 40001, ..want[1] }));
    assert!(s.d.r.rays.given_back(a_at, ""));
    for _ in 0..8 {
        // SAFETY: as above.
        unsafe { s.d.rec.strike_out() };
        s.d.r.frame();
    }
    s.d.write(plain, &floats(&corners(0.0, 2.0)));
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[small], &[1]) };
    s.top(&[(2.0, 5, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(50000, 2.0, 3, 0.0)));
    s.d.rec.tell();
    let line = s.d.r.rays.line();
    assert!(line.contains("2 built (0 of the game's files, 0 in place of an update), 2 brought up to date, 4 of instances (6 instances), 0 calls for both kinds at once, 1 made smaller; 2 buffers unpacked and 0 as they were"), "{line}");

    // Instances the card's builder must not see (it may never come back from them): of a structure that was given back, of memory nothing was
    // built in, of an address that is not ours or in the middle of ours, and one that lies nowhere. The good one behind them is hit.
    let unbuilt = s.d.r.rays.take(0x1000).unwrap();
    s.top(&[(0.0, 1, a_at), (0.0, 2, unbuilt), (0.0, 3, HIGH), (0.0, 4, small + 8), (f32::NAN, 5, small), (2.0, 6, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(60000, 2.0, 3, 0.0)));
    s.d.rec.segment();
    s.d.quiet();
}

/// Packed triangles of what moves are unpacked when it is built, and its updates find them so: also those of its smaller copy. Where the record names other
/// numbers, and where it is built anew, they are unpacked again. What rays hit is the same as with each update unpacking them. And so it is where one word is kept of
/// each triangle, and not its corners.
#[test]
fn an_update_finds_its_triangles_as_they_were_unpacked() {
    use super::super::super::rays::TEST_STAY;
    let run = |stay: bool, words: bool| {
        TEST_STAY.set(Some(stay));
        let s = Scene::keeping(words);
        let Some(mut s) = s else { return None };
        let (place, beside, packed, other) = (HIGH + 0x100, HIGH + 0x200, HIGH + 0xc04, HIGH + 0xd04);
        // (As in `rays_hit_what_was_described`: triangle 0 is the second three corners, triangle 1 the first.)
        let blocks = [2, 2, 9, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14];
        for at in [packed, other] {
            s.d.write(at, &blocks);
            s.d.write(at + 52, &[7, 1 | 2 << 16, 3 | 4 << 16, 5]);
        }
        let moved = |s: &Scene, z: f32| {
            for (at, x) in [(place, 0.0), (beside, 4.0)] {
                let all = [corners(x, z), corners(x + 2.0, z + 1.0)].concat();
                s.d.write(at, &all.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
            }
        };
        moved(&s, 5.0);
        let of = |s: &Scene, numbers, at| s.geometry([53, 6], [6, 6], 0, numbers, at, 12);
        // (One between the two that has no numbers.)
        let all = [of(&s, packed, place), s.geometry([0, 6], [0, 3], 0, 0, place, 12), of(&s, packed, beside)];
        let size = s.size_object(SIZES);
        let (record, at) = s.record(ALLOW_UPDATE | ALLOW_COMPACTION | 4, &all, size);
        let counts = |s: &Scene| [&s.d.r.rays.counts.unpacked, &s.d.r.rays.counts.stood].map(|n| n.load(Relaxed));
        let mut seen = Vec::new();
        let mut look = |s: &mut Scene, to: u64, again: u8, z: f32| {
            moved(s, z);
            // SAFETY: a record of the test's.
            unsafe { s.d.rec.build(&[record], &[to], &[again]) };
            s.top(&[(0.0, 1, to)]);
            let hits = s.hits();
            // (The first ray goes through two triangles at one place; which one it is told of is the card's.)
            let what: Vec<_> = hits.iter().map(|h| (h.far, h.what)).collect();
            assert!([10001, 10100].contains(&what[0].1) && what[0].0 == z + 10.0, "{what:?}");
            assert_eq!(what[1..5], [(z + 11.0, 10000), (z + 10.0, 10201), (z + 11.0, 10200), (0.0, 0)], "{what:?}");
            assert!(hits[..4].iter().all(|h| h.all == 5), "{hits:?}");
            seen.push(hits[1..].to_vec());
        };
        look(&mut s, at, 0, 5.0);
        assert_eq!(counts(&s), [2, 0]);
        look(&mut s, at, 1, 7.0);
        look(&mut s, at, 1, 3.0);
        assert_eq!(counts(&s), if stay { [2, 4] } else { [6, 0] });
        // Its smaller copy.
        let bytes = s.d.memory(SIZES, 2)[0];
        let small = s.d.r.rays.take(bytes.into()).expect("memory for a smaller one");
        // SAFETY: as above.
        unsafe { s.d.rec.make_small(&[at], &[small]) };
        look(&mut s, small, 1, 9.0);
        assert_eq!(counts(&s), if stay { [2, 6] } else { [8, 0] });
        // Numbers that lie elsewhere.
        becomes(record, of(&s, other, place));
        look(&mut s, small, 1, 4.0);
        look(&mut s, small, 1, 6.0);
        assert_eq!(counts(&s), if stay { [4, 8] } else { [12, 0] });
        // Built anew at the first place, and brought up to date there.
        look(&mut s, at, 0, 2.0);
        look(&mut s, at, 1, 8.0);
        assert_eq!(counts(&s), if stay { [6, 10] } else { [16, 0] });
        s.d.quiet();
        Some(seen)
    };
    let [by_corners, by_word] = [false, true].map(|words| {
        let both = [true, false].map(|stay| run(stay, words));
        TEST_STAY.set(None);
        assert_eq!(both[0], both[1], "words: {words}");
        both[0].clone()
    });
    // (The numbers stand behind the words, where they stood behind the corners.)
    assert_eq!(by_corners, by_word);
}

/// What moves keeps its full size where that is wanted: the engine is told it, the copy is whole, and rays hit the same in it, also once it was brought up to
/// date. One that does not move is made smaller all the same.
#[test]
fn what_moves_keeps_its_full_size_where_that_is_wanted() {
    let run = |whole: bool| {
        let mut s = Scene::new()?;
        s.d.r.rays.whole.store(whole, Relaxed);
        let (moves, stands) = (HIGH + 0x100, HIGH + 0x200);
        let write = |s: &Scene, at, z| s.d.write(at, &corners(0.0, z).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
        write(&s, moves, 3.0);
        write(&s, stands, 4.0);
        let of = |s: &mut Scene, n: u64, flags, at| {
            let one = s.geometry([0, 6], [0, 3], 0, 0, at, 12);
            let size = s.size_object(SIZES + 8 * n);
            s.record(flags, &[one], size)
        };
        let (a, b) = (of(&mut s, 0, ALLOW_UPDATE | ALLOW_COMPACTION | 4, moves), of(&mut s, 1, ALLOW_COMPACTION | 4, stands));
        // SAFETY: records of the test's, all through.
        unsafe { s.d.rec.build(&[a.0, b.0], &[a.1, b.1], &[0; 2]) };
        let told = s.d.memory(SIZES, 4);
        let full = s.d.r.rays.at(a.1).expect("its memory").0;
        assert_eq!((u64::from(told[0]) == full, told[1], told[3]), (whole, 0, 0), "{told:?} of {full}");
        assert!(told[2] > 0 && u64::from(told[2]) < s.d.r.rays.at(b.1).expect("its memory").0, "{told:?}");
        let small = [told[0], told[2]].map(|bytes| s.d.r.rays.take(bytes.into()).expect("memory for a smaller one"));
        unsafe { s.d.rec.make_small(&[a.1, b.1], &small) };
        s.top(&[(0.0, 1, small[0]), (2.0, 2, small[1])]);
        let mut seen = s.hits();
        write(&s, moves, 7.0);
        unsafe { s.d.rec.build(&[a.0], &[small[0]], &[1]) };
        s.top(&[(0.0, 3, small[0]), (2.0, 4, small[1])]);
        seen.extend(s.hits());
        assert_eq!((seen[0], seen[1]), (hit(10000, 3.0, 1, 0.0), hit(20000, 4.0, 1, 0.0)));
        assert_eq!(s.d.r.rays.line().contains("2 made smaller (1 of them kept their full size); "), whole);
        s.d.quiet();
        Some(seen)
    };
    assert_eq!(run(true), run(false));
}

/// One of eight structures of files is built as one that could be made smaller, and the card says how small; rays hit the same in all of them.
#[test]
fn the_card_says_how_small_the_structures_of_files_could_be() {
    const MANY: usize = 16;
    let run = |asks: bool| {
        let mut s = Scene::new()?;
        let corners_at = |i: usize| HIGH + 0x1000 + 36 * i as u64;
        let (records, places): (Vec<_>, Vec<_>) = (0..MANY)
            .map(|i| {
                s.d.write(corners_at(i), &corners(0.0, 3.0 + i as f32).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
                let one = s.geometry([0, 6], [0, 3], 0, 0, corners_at(i), 12);
                let (record, _) = s.record(4, &[one], 0);
                let file = super::super::super::rays::OfFile { record, bytes: 1 };
                let rays = &s.d.r.rays;
                // SAFETY: a record of the test's.
                let at = if asks { unsafe { rays.take_of_file(record + 0x28, file) } } else { rays.take_for(unsafe { rays.sizes_of(record + 0x28) }[0], Some(file)) };
                (record, at.expect("memory for a structure"))
            })
            .unzip();
        // SAFETY: as above.
        unsafe { s.d.rec.unpack(&places, &records) };
        s.top(&std::array::from_fn::<_, 8, _>(|n| (2.0 * n as f32, n as u32, places[n])));
        let hits = s.hits();
        s.d.quiet();
        let gauge = s.d.r.rays.gauge.as_ref().map(|g| g.answered());
        if let Some((answered, full, small)) = gauge {
            assert_eq!(answered, if asks { 2 } else { 0 });
            assert!(!asks || small > 0 && small < full, "{small} of {full}");
            assert_eq!(s.d.r.rays.line().contains("the card was asked about 2, which take "), asks);
        }
        assert!(s.d.r.rays.line().contains("16 built (16 of the game's files"), "{}", s.d.r.rays.line());
        Some(hits)
    };
    let both = [true, false].map(run);
    assert!(both[0].as_ref().is_none_or(|hits| hits.iter().enumerate().all(|(n, hit)| hit.far == 13.0 + n as f32)), "{both:?}");
    assert_eq!(both[0], both[1]);
}

/// The builds a list was told of since the last time, and for each of them where from, with which notes and flags.
fn builds(all: &std::sync::Mutex<Vec<String>>) -> (Vec<String>, Vec<[u64; 4]>) {
    let said = std::mem::take(&mut *all.lock().unwrap());
    let places = said.iter().filter_map(|s| s.strip_prefix("its places: ")).map(|s| {
        let mut words = s.split(' ').map(|w| u64::from_str_radix(w, 16).unwrap());
        std::array::from_fn(|_| words.next().unwrap())
    });
    (said.iter().filter(|s| s.starts_with("build ")).cloned().collect(), places.collect())
}

/// Builds a structure and ends the list. Where the builder had its notes.
fn built_in_a_list(s: &mut Scene, all: &std::sync::Mutex<Vec<String>>) -> u64 {
    let geometry = s.geometry([57, 6], [3, 3], 0, HIGH + 0x400, HIGH + 0x100, 12);
    let (record, at) = s.record(4, &[geometry], 0);
    all.lock().unwrap().clear();
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[record], &[at], &[]) };
    s.d.rec.end();
    let (_, places) = builds(all);
    assert_eq!(places.len(), 1);
    places[0][2]
}

/// A scene whose lists write down what they are told and stay at the card until a test says that it is through with them.
fn at_the_card(list: ID3D12GraphicsCommandList7, compute: bool) -> Option<Scene> {
    let mut s = Scene::with(Some(list))?;
    s.d.rec = Recorder::new(s.d.r.clone(), s.d.ctx, compute, Arc::default()).expect("a recorder");
    s.d.ran.lock().unwrap().at_the_card = Some(Vec::new());
    Some(s)
}

/// The title gives lists of a compute context to whichever of four queues is free, and no wait of ours stands between two of them. So what one builds in is no
/// other's until the card is through with it. Lists for graphics run one behind the other: all of them build in the same memory, as they always did.
#[test]
fn builds_of_lists_that_may_run_beside_each_other_work_in_memory_of_their_own() {
    for compute in [false, true] {
        let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
        let Some(mut s) = at_the_card(list, compute) else { return };
        let first = built_in_a_list(&mut s, all);
        let second = built_in_a_list(&mut s, all);
        if !compute {
            assert_eq!(first, second, "the one behind the other");
            assert!(!s.d.r.rays.line().contains("compute queues") && s.d.r.rays.counts.benches.load(Relaxed) == 1, "{}", s.d.r.rays.line());
            continue;
        }
        assert_ne!(first, second, "the card is not through with the first list");
        let third = built_in_a_list(&mut s, all);
        assert!(third != first && third != second, "nor with either of them");
        // (The second is through, before the first.)
        s.d.ran.lock().unwrap().at_the_card.as_mut().unwrap().remove(1);
        assert_eq!(built_in_a_list(&mut s, all), second, "what nobody has any more is taken again");
        s.d.ran.lock().unwrap().at_the_card = Some(Vec::new());
        assert!([first, second, third].contains(&built_in_a_list(&mut s, all)));
    }
}

/// Where a batch is so long that it goes on in other lists, it works in the same memory there. That is another's only when the card is through with all of them.
#[test]
fn a_batch_that_is_cut_keeps_its_memory_until_both_lists_are_through() {
    use super::super::super::card::{Intel, TEST_INTEL};
    let (_, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    TEST_INTEL.set(Some(Intel::Other));
    let scene = at_the_card(list, true);
    if let Some(mut s) = scene {
        let of = |s: &mut Scene, n: usize| {
            let geometry = s.geometry([0, 6], [0, 3], 0, 0, HIGH + 0x1000 + 36 * n as u64, 12);
            s.record(ALLOW_COMPACTION | 4, &[geometry], 0)
        };
        let (records, places): (Vec<_>, Vec<_>) = (0..70).map(|n| of(&mut s, n)).unzip();
        // SAFETY: records of the test's.
        unsafe { s.d.rec.build(&records, &places, &[]) };
        s.d.rec.end();
        let pieces = || s.d.r.rays.lent.counted()[..2].to_vec();
        let through = || drop(s.d.ran.lock().unwrap().at_the_card.as_mut().unwrap().remove(0));
        let lists = s.d.ran.lock().unwrap().at_the_card.as_ref().unwrap().len();
        assert!(lists > 1, "it was to be cut");
        for left in (1..=lists).rev() {
            assert_eq!(pieces(), [0, 1], "one memory, and the last {left} of {lists} lists have it still");
            through();
        }
        assert_eq!(pieces(), [1, 1], "all of them are through");
    }
    TEST_INTEL.set(None);
}

/// A card that gives no more memory costs a list for a compute queue no build: it works in what the last one has, as all did before. Only where there is nothing at all
/// it is left out, and the log says why.
#[test]
fn a_full_card_costs_no_build_where_there_is_memory_to_share() {
    for first_ones in [true, false] {
        let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
        let Some(mut s) = at_the_card(list, true) else { return };
        let first = first_ones.then(|| built_in_a_list(&mut s, all));
        let lent = s.d.r.rays.lent.clone();
        lent.none.store(true, Relaxed);
        if let Some(first) = first {
            assert_eq!(built_in_a_list(&mut s, all), first);
            // (Not in the same breath: the line asks for the same lock.)
            let whys = s.d.r.whys.lock().unwrap().len();
            assert_eq!((lent.told()[0], whys), (1, 0), "{}", s.d.r.line());
            assert!(s.d.r.rays.line().contains("; 1 times a list got what the last one still had (1 of them because the card gave none)"), "{}", s.d.r.rays.line());
            continue;
        }
        let geometry = s.geometry([57, 6], [3, 3], 0, HIGH + 0x400, HIGH + 0x100, 12);
        let (record, at) = s.record(4, &[geometry], 0);
        // SAFETY: a record of the test's.
        unsafe { s.d.rec.build(&[record], &[at], &[]) };
        s.d.rec.end();
        let said = s.d.r.whys.lock().unwrap().contains_key("the card gives none");
        assert!(builds(all).1.is_empty() && said, "{}", s.d.r.line());
    }
}

/// Whether a build was told of numbers, corners or boxes that lie at address 0.
fn at_nought(said: &str) -> bool {
    said.split(", ").skip(1).any(|of| {
        let words: Vec<&str> = of.split(' ').collect();
        // ("N numbers at A of M corners at B", "N boxes at A")
        words.last() == Some(&"0") && (words[0] != "0" || words.len() > 4 && words[5] != "0")
    })
}

#[test]
fn what_lies_at_nought_is_seen() {
    let none = "build anew, 0 numbers at 0 of 0 corners at 0, 3 numbers at 40 of 3 corners at 50, 0 boxes at 0, 1 boxes at 60";
    assert!(!at_nought(none));
    for bad in ["6 numbers at 40 of 0 corners at 0", "0 numbers at 0 of 3 corners at 0", "2 boxes at 0"] {
        assert!(at_nought(&format!("{none}, {bad}")), "{bad}");
    }
}

/// The same record, with this geometry in it from here on.
fn becomes(record: usize, geometry: [u64; 7]) {
    // SAFETY: a record of these tests', whose geometry lies where it says.
    put(unsafe { get::<Inputs>(record + 0x28) }.at as usize, geometry);
}

/// D3D12 lets an update change where corners are, and not how many. A record that loses its corners, or gets them back, is a build from the ground up, with
/// as many notes as that takes; also where only the way from one corner to the next goes, which the record's counts and formats do not say.
#[test]
fn a_structure_whose_corners_come_or_go_is_built_anew() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = Scene::with(Some(list)) else { return };
    let (place, numbers) = (HIGH + 0x100, HIGH + 0x4000);
    let boxes = |stride| [1 | 1 << 32, 2, place, stride, 0, 0, 0];
    let many = [3 * 1000, 300];
    let cases = [
        ("no corners", s.geometry([57, 6], many, 0, numbers, place, 12), s.geometry([57, 6], [many[0], 0], 0, numbers, place, 12)),
        ("no bytes from one to the next", s.geometry([57, 6], many, 0, numbers, place, 12), s.geometry([57, 6], many, 0, numbers, place, 0)),
        ("corners that count themselves", s.geometry([0, 6], [0, 300], 0, 0, place, 12), s.geometry([0, 6], [0, 300], 0, 0, place, 0)),
        ("one triangle", s.geometry([0, 6], [0, 3], 0, 0, place, 12), s.geometry([0, 6], [0, 3], 0, 0, place, 0)),
        ("the engine's formats", s.geometry([53, 16], [600, 600], 0, numbers, place, 8), s.geometry([53, 16], [600, 0], 0, numbers, place, 8)),
        ("boxes", boxes(24), boxes(0)),
    ];
    for (what, with, without) in cases {
        let (a, a_at) = s.record(ALLOW_UPDATE | 4, &[with], 0);
        let (b, b_at) = s.record(ALLOW_UPDATE | 4, &[with], 0);
        let sizes = [with, without].map(|g| {
            let g = super::super::super::rays::Geometry(g);
            s.d.r.rays.sizes(&Inputs::new(1, ALLOW_UPDATE | 4, 1, 1), &[g.without_corners().unwrap_or(g)])
        });
        let mut got = Vec::new();
        for (again, geometry) in [(0, with), (1, without), (1, without), (1, with), (1, with)] {
            [a, b].iter().for_each(|&record| becomes(record, geometry));
            all.lock().unwrap().clear();
            // SAFETY: records of the test's.
            unsafe { s.d.rec.build(&[a, b], &[a_at, b_at], &[again; 2]) };
            let (said, places) = builds(all);
            assert_eq!((said.len(), places.len()), (2, 2), "{what}: {said:?}");
            assert!(!said.iter().any(|said| at_nought(said)), "{what}: {said:?}");
            let anew = said[0].starts_with("build anew");
            assert_eq!((places[0][1], places[0][3] & 0x20), if anew { (0, 0) } else { (a_at, 0x20) }, "{what}: from where, and whether it is an update");
            // (The notes of the second lie behind those of the first.)
            let [_, notes, of_update] = sizes[usize::from(geometry == without)];
            let has = places[1][2] - places[0][2];
            assert!(has >= if anew { notes } else { of_update }, "{what}: {has} bytes of notes, a build takes {notes}, an update {of_update}");
            got.push(anew);
        }
        assert_eq!(got, [true, true, false, true, false], "{what}");
    }
}

/// The engine takes the memory it is told of for a record as it stands. What is built of it in the end has to fit, also where the record has nothing in it, or
/// a geometry with nothing in it beside others.
#[test]
fn a_record_with_nothing_in_it_has_room_for_what_is_built() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = Scene::with(Some(list)) else { return };
    let (place, numbers) = (HIGH + 0x100, HIGH + 0x4000);
    let of = |s: &Scene, counts, stride| s.geometry([57, 6], counts, 0, numbers, place, stride);
    let (full, none, bare, flat) = (of(&s, [300, 200], 12), of(&s, [0, 0], 12), of(&s, [3, 0], 12), of(&s, [3, 3], 0));
    let boxes = |count, stride| [1 | 1 << 32, count, place, stride, 0, 0, 0];
    let records = [
        ("none", vec![none]),
        ("none beside a full one", vec![full, none]),
        ("three of none beside a full one", vec![none, full, none, none]),
        ("twenty of none", vec![none; 20]),
        ("without corners", vec![bare]),
        ("without corners beside a full one", vec![bare, full, flat]),
        ("twenty without corners", vec![bare; 20]),
        ("no box", vec![boxes(0, 24)]),
        ("no box beside a full one", vec![boxes(5, 24), boxes(0, 24), boxes(2, 0)]),
    ];
    for (what, geometries) in records {
        for flags in [4, ALLOW_UPDATE | 4, ALLOW_UPDATE | 8, ALLOW_COMPACTION | 4] {
            let (record, at) = s.record(flags, &geometries, 0);
            all.lock().unwrap().clear();
            // SAFETY: a record of the test's.
            unsafe { s.d.rec.build(&[record], &[at], &[]) };
            let said = builds(all).0;
            assert!(!s.d.r.whys.lock().unwrap().contains_key("a structure that takes more than its memory"), "{what}, flags {flags}");
            assert_eq!((said.len(), said[0].split(", ").count() - 1), (1, geometries.len()), "{what}, flags {flags}: {said:?}");
            assert!(!at_nought(&said[0]), "{what}, flags {flags}: {}", said[0]);
        }
    }
}

/// On the card: rays hit nothing of the geometry while it has no corners, and hit it again when it has some; the other one of the structure stays.
#[test]
fn rays_hit_corners_that_came_back() {
    let Some(mut s) = Scene::new() else { return };
    let (place, other, numbers) = (HIGH + 0x100, HIGH + 0x200, HIGH + 0x400);
    let words = |c: [[f32; 3]; 3]| c.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();
    s.d.write(place, &words(corners(0.0, 5.0)));
    s.d.write(other, &words(corners(2.0, 6.0)));
    s.d.write(numbers, &[1 << 16, 2]);
    let with = s.geometry([57, 6], [3, 3], 0, numbers, place, 12);
    let good = s.geometry([57, 6], [3, 3], 0, numbers, other, 12);
    for (what, without) in [("no corners", s.geometry([57, 6], [3, 0], 0, numbers, place, 12)), ("no bytes from one to the next", s.geometry([57, 6], [3, 3], 0, numbers, place, 0))] {
        let before = s.d.r.rays.counts.anew.load(Relaxed);
        let (record, at) = s.record(ALLOW_UPDATE | 4, &[with, good], 0);
        for (again, geometry) in [(0, with), (1, without), (1, without), (1, with), (1, with)] {
            becomes(record, geometry);
            // SAFETY: a record of the test's.
            unsafe { s.d.rec.build(&[record], &[at], &[again]) };
            s.top(&[(0.0, 1, at)]);
            // (How many triangles are kept beside it is not asked here.)
            let hits: Vec<Hit> = s.hits().into_iter().map(|hit| Hit { all: 0, ..hit }).collect();
            let want = [if geometry == with { hit(10000, 5.0, 0, 0.0) } else { MISS }, hit(10100, 6.0, 0, 2.0), MISS];
            assert_eq!(hits[..3], want, "{what}");
        }
        assert_eq!(s.d.r.rays.counts.anew.load(Relaxed) - before, 2, "{what}: once without, once with them again");
    }
}

/// A packed geometry whose triangles are turned and that has no corners is said to be without corners, and nothing else: it is still packed.
#[test]
fn a_packed_geometry_without_corners_is_said_to_be_that_alone() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = Scene::with(Some(list)) else { return };
    let bare = s.geometry([53, 16], [6, 0], 0, HIGH + 0x400, HIGH + 0x100, 0x8008);
    // (Nor is one the record has no triangles of said to be anything.)
    let empty = s.geometry([53, 16], [0, 0], 0, 0, 0, 0x8008);
    let (record, at) = s.record(4, &[bare, empty], 0);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[record], &[at], &[]) };
    let said = builds(all).0;
    assert!(said.len() == 1 && !at_nought(&said[0]), "{said:?}");
    let whys = std::mem::take(&mut *s.d.r.whys.lock().unwrap());
    assert_eq!(whys.into_iter().collect::<Vec<_>>(), [("a geometry without corners is built of none".to_owned(), 1)]);
}

/// The programs that write a structure's triangles down beside it get none for a geometry with nothing in it, and nobody writes behind the room there is: how
/// many are written, and behind how many, is in the thirteenth and fourteenth of the words each gets; how many there are in all in the last.
#[test]
fn nothing_is_written_beside_a_structure_for_what_is_not_there() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = Scene::with(Some(list)) else { return };
    let (place, numbers) = (HIGH + 0x100, HIGH + 0x4000);
    let of = |s: &Scene, formats, counts, stride| s.geometry(formats, counts, 0, numbers, place, stride);
    let full = of(&s, [57, 6], [9, 3], 12);
    let nothing = [of(&s, [57, 6], [6, 0], 12), of(&s, [57, 6], [6, 3], 0), of(&s, [0, 6], [0, 6], 0), of(&s, [57, 6], [0, 0], 12), of(&s, [53, 16], [6, 0], 0x8008), of(&s, [57, 6], [0, 3], 12)];
    for none in nothing {
        for (order, expected) in [(vec![none, full], vec![[0, 0], [3, 0]]), (vec![full, none, full, none], vec![[3, 0], [0, 3], [3, 3], [0, 6]]), (vec![none, none], vec![[0, 0], [0, 0]])] {
            let (record, at) = s.record(4, &order, 0);
            all.lock().unwrap().clear();
            // SAFETY: a record of the test's.
            unsafe { s.d.rec.build(&[record], &[at], &[]) };
            let words: Vec<Vec<u32>> = all.lock().unwrap().iter().filter_map(|said| said.strip_prefix("compute words 0 ")).map(|w| w.split(' ').map_while(|w| u32::from_str_radix(w, 16).ok()).collect()).collect();
            let beside: Vec<&Vec<u32>> = words.iter().filter(|w| w.len() == 24).collect();
            assert_eq!(beside.iter().map(|w| [w[12], w[13]]).collect::<Vec<_>>(), expected, "{none:x?}");
            let there: u32 = expected.iter().map(|e| e[0]).sum();
            assert!(beside.iter().all(|w| w[23] == there && w[12] + w[13] <= there), "{none:x?}: {beside:?}");
        }
    }
}

/// The line on structures says in how many something empty lies beside something full: one of empty ones alone is none of those.
#[test]
fn structures_of_nothing_but_nothing_are_not_counted_beside_full_ones() {
    let (_all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = Scene::with(Some(list)) else { return };
    let (empty, bare) = (s.geometry([57, 6], [0, 0], 0, 0, 0, 12), s.geometry([57, 6], [6, 0], 0, HIGH + 0x400, HIGH + 0x100, 12));
    let full = s.geometry([0, 6], [0, 3], 0, 0, HIGH + 0x100, 12);
    let mut says = |geometries: &[[u64; 7]], what: &str| {
        let (record, at) = s.record(4, geometries, 0);
        // SAFETY: a record of the test's.
        unsafe { s.d.rec.build(&[record], &[at], &[]) };
        let line = s.d.r.rays.line();
        assert!(line.contains(&format!("; geometries with nothing to build: {what};")), "{what}: {line}");
    };
    says(&[empty, bare], "1 by their records, 1 for want of corners, beside full ones in 0 structures");
    says(&[full], "1 by their records, 1 for want of corners, beside full ones in 0 structures");
    says(&[full, empty, bare], "2 by their records, 2 for want of corners, beside full ones in 1 structures");
}

/// The recorder's own programs for the list of places leave nothing set that it takes for the title's: what is dispatched behind them in the same list runs the
/// title's program.
#[test]
fn a_dispatch_behind_what_goes_is_the_titles() {
    let Some(mut s) = kept_by_the_card(None) else { return };
    s.d.write(HIGH + 0x100, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    s.d.write(HIGH + 0x200, &corners(0.0, 7.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    s.d.write(HIGH + 0x400, &[1 << 16, 2]);
    let [near, far] = [0x100, 0x200].map(|at| s.geometry([57, 6], [3, 3], 0, HIGH + 0x400, HIGH + at, 12));
    let [(a, near), (b, far), (c, old)] = [near, far, near].map(|g| s.record(4, &[g], 0));
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&[a, b, c], &[near, far, old], &[]) };
    s.top(&[(0.0, 1, near)]);
    let first = s.hits();
    s.top(&[(0.0, 2, far)]);
    let second = s.hits();
    assert!(first[0] == hit(10000, 5.0, 1, 0.0) && second[0] == hit(20000, 7.0, 1, 0.0), "{first:?} {second:?}");
    s.d.r.rays.given_back(old, "");
    (0..4).for_each(|_| s.d.r.frame());
    // Both in one list, with what goes between them: the results are the second one's.
    s.top(&[(0.0, 1, near)]);
    // SAFETY: the context is as the engine leaves it before a dispatch.
    unsafe { s.d.rec.dispatch([1, 1, 1], None) };
    let (record, to) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    s.d.rec.end();
    let words = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits).into_iter().chain([2 | 0xff << 24, 0, far as u32, (far >> 32) as u32]).collect::<Vec<_>>();
    s.d.write(INSTANCES, &words);
    // SAFETY: as above.
    unsafe {
        s.d.rec.build(&[record], &[to], &[]);
        // (The title's program is set from here on.)
        s.d.rec.dispatch([1, 1, 1], None);
        assert!(s.d.r.rays.goes());
        s.d.rec.strike_out();
        assert!(!s.d.r.rays.goes());
    }
    s.show(to);
    let third = s.hits();
    assert_eq!(third[0], second[0], "the title's program ran behind it");
}

/// More words than one dispatch writes go in two.
#[test]
fn many_words_are_all_said() {
    let (all, list) = super::super::super::noted::tests::told(false, std::time::Duration::ZERO);
    let Some(mut s) = kept_by_the_card(Some(list)) else { return };
    const MANY: usize = 4096 + 70;
    let is = super::super::super::rays::Built { flags: 0, sum: 7, small: false, top: false };
    let ats: Vec<u64> = (0..MANY).map(|_| s.d.r.rays.take(256).expect("memory for a structure")).collect();
    ats.iter().for_each(|&at| _ = s.d.r.rays.built(at, is, 64, false, &mut Vec::new()));
    ats.iter().for_each(|&at| _ = s.d.r.rays.given_back(at, ""));
    (0..4).for_each(|_| s.d.r.frame());
    all.lock().unwrap().clear();
    // SAFETY: as the frame's end does it.
    unsafe { s.d.rec.strike_out() };
    let said: Vec<String> = all.lock().unwrap().iter().filter(|s| s.starts_with("dispatch")).cloned().collect();
    assert_eq!(said, ["dispatch 64 1 1", "dispatch 2 1 1"]);
}
