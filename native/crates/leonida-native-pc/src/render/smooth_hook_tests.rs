//! The filters behind programs of the tests' that have the sums of the engine's steps, and their textures where those have them.
use super::super::super::{records, rr};
use super::super::super::smooth::tests::{ONE, axes, constants, direction, red};
use super::super::super::smooth::{ask_fog, ask_water, dots};
use super::*;

const SCENE: u8 = 0;
const PASS: u8 = 1;

/// Light in stripes: one column in four is four times as bright.
const FOG: &str = "RWTexture2D<uint> light : register(u0, space2); RWTexture2D<float4> clear : register(u1, space2); RWTexture2D<float> far : register(u2, space2);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) {
        bool fresh = p.x % 4 == 1; light[p] = fresh ? 0x90000100 | 256 << 9 | 256 << 18 : 0x80000100 | 256 << 9 | 256 << 18;
        clear[p] = float4(fresh ? 0.25 : 0.75, 0, 0, 1); far[p] = 5; }";
/// Flat water, and rays whose light is 2 everywhere; the step's own picture is 7.
const WATER: &str = "RWTexture2D<uint> rays : register(u0, space2); RWTexture2D<float2> went : register(u1, space2); RWTexture2D<float3> light : register(u2, space2);
    RWTexture2D<float4> faces : register(u3, space2); RWTexture2D<float4> faced : register(u4, space2); RWTexture2D<float> far : register(u5, space2);
    RWTexture2D<float> bright : register(u6, space2); RWTexture2D<uint> lit : register(u7, space2);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) {
        rays[p] = UP; went[p] = 10; light[p] = 2; faces[p] = faced[p] = float4(0, 8, 128, 16) / 255; far[p] = 0.02; bright[p] = 1; lit[p] = 7; }";
/// Both pictures of fog as the engine traces them, half as bright near by as further off, the third point of each tile spoiled: far too blue, without red, and
/// clearer than the others.
const TRACES: &str = "Texture2D<float2> far : register(t0, space2); Texture2D<float> before : register(t1, space2);
    RWTexture2D<float4> light : register(u0, space2); RWTexture2D<float4> clear : register(u1, space2); RWTexture2D<float4> near_light : register(u2, space2);
    RWTexture2D<float4> near_clear : register(u3, space2); RWTexture2D<uint> other : register(u4, space2);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) {
        bool dot = p.x == 2 && p.y % 4 == 0; float4 l = dot ? float4(0, 0.5, 300, 0) : 0.5, c = dot ? 1 : 0.25;
        light[p] = l * (far[p].y > 10 ? 0.5 : 1); clear[p] = c; near_light[p] = l * (before[p] > 10 ? 0.25 : 0.5); near_clear[p] = c * 0.5; other[p] = 1; }";
const NOTHING: &str = "[numthreads(8, 8, 1)] void main() {}";
const SHOWS: &str = "Texture2D<uint> whole : register(t0, space2); Texture2D<float4> flat : register(t1, space2); RWByteAddressBuffer o : register(u4, space1);
    [numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) { uint at = 32 * (p.y * 8 + p.x); o.Store(at, whole[p]); o.Store4(at + 16, asuint(flat[p])); }";

/// A desk, the engine's step, and textures for it.
struct Step {
    d: Desk,
    programs: [usize; 2],
    pictures: Vec<usize>,
    /// The card reads the step's number of groups there.
    counted: Option<u64>,
}

impl Step {
    /// `textures`: the format of each, how large it is, the entry the step writes it at, and the one it reads it at (that of the first table: 100
    /// and up).
    fn new(name: &str, sum: u64, source: &str, textures: &[(u32, u32, u32, Option<u32>)], bytes: &[(u32, u32)], constant: &[(u32, u32)]) -> Option<Step> {
        Step::reading(name, sum, [source, SHOWS], 0, textures, bytes, constant)
    }

    /// The step's own program reads the first `only` of them, from `t0, space2` on, and writes the others alone. (One with nothing in it leaves them as they
    /// are, and takes all it would write from the heap by its number.) The second source is what comes next.
    fn reading(
        name: &str,
        sum: u64,
        sources: [&str; 2],
        only: usize,
        textures: &[(u32, u32, u32, Option<u32>)],
        bytes: &[(u32, u32)],
        constant: &[(u32, u32)],
    ) -> Option<Step> {
        let code: Vec<_> = sources.iter().map_while(|s| compiled("cs_6_0", s)).collect();
        let Ok([step, shows]) = <[Vec<u8>; 2]>::try_from(code) else { return None };
        let of = |srvs, uavs| Data { srvs, uavs, ..Data::of(COMPUTE) };
        let written = (0..).zip(&textures[only..]).map(|(i, t)| [i, u32::from(PASS), t.2, 2]).collect();
        let is_read = (0..).zip(&textures[..only]).map(|(i, t)| [i, u32::from(PASS), t.3.unwrap(), 2]).collect();
        let shown = Data { roots: [vec![], vec![], vec![4]], ..of(vec![[0, u32::from(SCENE), 0, 2], [1, u32::from(SCENE), 1, 2]], vec![]) };
        let own = if sources[0] == NOTHING {
            Data { slot_views: textures[only..].iter().map(|t| [u32::from(PASS), t.2]).collect::<std::collections::BTreeSet<_>>().into_iter().collect(), ..of(is_read, vec![]) }
        } else {
            of(is_read, written)
        };
        let all = [(sum, 3, 0, own.written(), step), (0x60, 3, 0, shown.written(), shows)];
        let mut d = Desk::new(name, &all, &[sum, 0x60].map(|s| Object { programs: vec![(5, s)], parts: vec![] }))?;

        let mut pictures = vec![];
        let (mut read, mut write) = ([vec![(16, 0), (18, 1)], vec![]], vec![]);
        for (i, &(format, size, at, seen)) in textures.iter().enumerate() {
            let object = api::plain([3, 0, 0, 0, size, 0, size, 1 | 1 << 16, format, 1, 0, 0, UNORDERED, 0], 0);
            for unordered in [false, true] {
                let slot = 40 + 2 * i as u32 + u32::from(unordered);
                let words = if unordered { [format, 4, 0, 0, 0, 0, 0, 0, 0, 0] } else { [format, 4, 0x1688, 0, 0, 1, 0, 0, 0, 0] };
                put(d.record(slot), records::of_object(unordered, Name::of(object), Some(&words), 0).unwrap());
                // SAFETY: the record written above.
                unsafe { d.r.views.record(slot, d.record(slot) as u64) };
                d.bind(usize::from(unordered), 2 * i, d.record(slot));
            }
            write.push((2 * i as u32, at));
            if let Some(entry) = seen {
                read[usize::from(entry < 80)].push((2 * i as u32, entry));
            }
            d.rec.first_use(object, [0xffff; 3], true);
            if i < only {
                // (Somebody wrote it before the step reads it.)
                d.rec.texture_barrier([3, 6], object, [u32::MAX, 0, 0, 0, 0, 0]);
            }
            pictures.push(object);
        }
        let mut raw = vec![];
        for (i, &(entry, at)) in (20..).zip(bytes) {
            put(d.record(60 + i), records::of_object(true, Name::of(api::buffer(HIGH + u64::from(at), 4096)), Some(&[39, 1, 0, 0, 28, 0, 0, 0, 1, 0]), 0).unwrap());
            // SAFETY: as above.
            unsafe { d.r.views.record(60 + i, d.record(60 + i) as u64) };
            d.bind(0, i as usize, d.record(60 + i));
            raw.push((i, entry));
        }
        read[0].extend(raw);
        let of_table = |table: bool| -> Vec<_> { (0..).step_by(2).zip(constant).filter(|(_, c)| (c.0 < 80) == table).map(|(slot, c)| (slot, c.0)).collect() };
        for (slot, &(_, at)) in (0..).step_by(2).zip(constant) {
            d.constants(slot, HIGH + u64::from(at), 480);
        }
        let scene = d.layout(130, &read[0], &[], &of_table(false));
        let pass = d.layout(40, &read[1], &write, &of_table(true));
        let programs = [1usize, 2].map(|object| {
            let p = d.m.take(0x130);
            put(p + 0xe8, [scene, pass]);
            put(p + 0x108, [SCENE, PASS, 0xff, 0xff]);
            put(p + 0x112, [4u8, 1]);
            put(p + 0x120, object);
            p
        });
        d.set(Pipe::Compute.values().3, RESULTS);
        Some(Step { d, programs, pictures, counted: None })
    }

    fn run(&mut self, program: usize) {
        self.d.set(at::PROGRAM, self.programs[program]);
        self.d.raise(engine::table_bits(0) | engine::table_bits(1));
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { self.d.rec.dispatch([1, 1, 1], self.counted.filter(|_| program == 0)) };
    }

    /// The step runs. After that a row in the middle of two of its textures: a word, and the first of four numbers.
    fn row(&mut self, whole: usize, flat: usize) -> Vec<(u32, f32)> {
        self.run(0);
        for (slot, i) in [(16, whole), (18, flat)] {
            self.d.bind(0, slot, self.d.record(40 + 2 * i as u32));
            self.d.rec.texture_barrier([3, 6], self.pictures[i], [u32::MAX, 0, 0, 0, 0, 0]);
        }
        self.run(1);
        let all = self.d.results(8 * 64);
        for i in [whole, flat] {
            self.d.rec.texture_barrier([6, 3], self.pictures[i], [u32::MAX, 0, 0, 0, 0, 0]);
        }
        (0..8).map(|x| 8 * (4 * 8 + x)).map(|at| (all[at], f32::from_bits(all[at + 4]))).collect()
    }
}

#[test]
fn fog_is_evened_out_behind_the_step_that_makes_it() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let textures = [(42, 8, 22, None), (24, 8, 25, None), (41, 8, 30, Some(15))];
    let Some(mut step) = Step::new("fog", 0x982f_3ccc_d5c0_4294, FOG, &textures, &[], &[]) else { return };
    // Off: as the step leaves it.
    let row = step.row(0, 1);
    assert!((0..8).all(|x| (red(row[x].0) - if x % 4 == 1 { 4.0 } else { 1.0 }).abs() < 0.01), "{row:x?}");
    ask_fog(true);
    let row = step.row(0, 1);
    ask_fog(false);
    assert!((2..6).all(|x| (red(row[x].0) - 1.75).abs() < 0.01 && (row[x].1 - 0.625).abs() < 0.002), "{row:x?}");
    // Another program with the same textures is left alone.
    assert!((red(step.row(0, 1)[1].0) - 4.0).abs() < 0.01);
    step.d.quiet();
}

/// The first row of the second tile in the traced light, how much is seen through it, and the same for what lies before glass, as whoever comes next finds
/// them. (The picture of the frame's fog and the one the engine keeps of it for the next are put together from these four.)
fn traced(step: &mut Step) -> [Vec<f32>; 4] {
    [2, 3, 4, 5].map(|picture| step.row(6, picture).iter().map(|w| w.1).collect())
}

/// A step's program with the sum `sum` that traces fog, and what comes `next`.
fn tracing(name: &str, sum: u64, next: &str) -> Option<Step> {
    tracing_by(name, sum, [TRACES, next], 24)
}

/// The same by another program, and with how much is seen through the fog before glass in a format of its own.
fn tracing_by(name: &str, sum: u64, sources: [&str; 2], near_clear: u32) -> Option<Step> {
    let fog = [(16, 8, 30, Some(5)), (41, 8, 31, Some(8)), (10, 8, 16, None), (24, 8, 10, None), (10, 8, 14, None), (near_clear, 8, 9, None), (42, 8, 20, None)];
    let mut step = Step::reading(name, sum, sources, 2, &fog, &[], &[])?;
    // (As the engine has it: how many tiles there are of a kind is counted on the card.)
    step.d.write(HIGH + 0x7000, &[1, 1, 1]);
    step.counted = Some(HIGH + 0x7000);
    Some(step)
}

#[test]
fn lone_dots_are_out_of_the_traced_fog_before_anything_reads_it() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut step) = tracing("traced fog", 0xc7fe_ccae_4e01_e454, SHOWS) else { return };
    let near = |v: f32, of: f32| (v - of).abs() < 0.002;
    let shows = |rows: [Vec<f32>; 4], dot: [f32; 4], what: &str| {
        let is = [0.5, 0.25, 0.25, 0.125];
        assert!((0..4).all(|i| (0..8).all(|x| near(rows[i][x], if x == 2 { dot[i] } else { is[i] }))), "{what}: {rows:?}");
    };
    // By itself on no card of ours: as the engine leaves it. (New textures: all is as near as can be.)
    shows(traced(&mut step), [0.0, 1.0, 0.0, 0.5], "not asked for");
    dots::TEST.set(Some(true));
    let rows = traced(&mut step);
    shows(rows, [0.5, 0.25, 0.25, 0.125], "asked for");
    // In the engine's own list, which goes on behind it; and the engine's same program right behind ours is the engine's: it leaves its dots.
    step.run(0);
    let goes_on = step.d.rec.open.is_some();
    dots::TEST.set(Some(false));
    let again = step.row(6, 2);
    dots::TEST.set(None);
    assert!(goes_on, "the list ended");
    assert!(near(again[2].1, 0.0) && near(again[3].1, 0.5), "ours ran in the place of the engine's: {again:?}");
    step.d.quiet();
}

/// A made-up way to put a frame's fog together, not the engine's own: every traced point is spread over those around it, and a tenth of that goes into the
/// picture that is kept from frame to frame (its blue first).
const KEEPS: &str = "Texture2D<uint> whole : register(t0, space2); Texture2D<float4> traced : register(t1, space2); RWByteAddressBuffer kept : register(u4, space1);
    [numthreads(8, 8, 1)] void main(int2 p : SV_DispatchThreadID) {
        float3 sum = 0; for (int i = 0; i < 9; ++i) sum += traced[clamp(p + int2(i % 3, i / 3) - 1, 0, 7)].bgr;
        uint at = 32 * (p.y * 8 + p.x) + 16; kept.Store3(at, asuint(lerp(asfloat(kept.Load3(at)), sum / 9, 0.1))); }";

/// A point far too blue goes in with every frame, and is not in the picture that is kept, where it would stay for many more. (That the engine's own program puts
/// its fog together from the same four textures was read in captured frames; no test can show it.)
#[test]
fn a_dot_that_goes_in_is_not_in_the_picture_that_is_kept() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let kept = |on: bool| {
        let mut step = tracing("kept fog", 0xc7fe_ccae_4e01_e454, KEEPS)?;
        dots::TEST.set(Some(on));
        let rows = [(); 3].map(|()| step.row(6, 2));
        dots::TEST.set(None);
        step.d.quiet();
        Some(rows[2].iter().map(|w| w.1).collect::<Vec<_>>())
    };
    let (Some(without), Some(with)) = (kept(false), kept(true)) else { return };
    // (All the fog is as blue as 0.5, of which three frames bring this.)
    let clean = 0.5 * (1.0 - 0.9f32.powi(3));
    assert!((1..4).all(|x| without[x] > 50.0 * clean) && (5..8).all(|x| (without[x] - clean).abs() < 0.001), "the dot is no dot: {without:?}");
    assert!(with.iter().all(|v| (v - clean).abs() < 0.001), "{with:?}, not {clean}");
}

/// A texture of the step's gets these bytes.
fn put_texels<const N: usize>(step: &Step, picture: usize, texel: impl Fn(u32, u32) -> [u8; N]) {
    const PITCH: u32 = 256;
    let tex = step.d.r.textures.get(step.pictures[picture]).unwrap();
    let mut rows = vec![0u8; 8 * PITCH as usize];
    for (x, y) in (0..8).flat_map(|y| (0..8).map(move |x| (x, y))) {
        rows[(y * PITCH) as usize + x as usize * N..][..N].copy_from_slice(&texel(x, y));
    }
    let gpu = &step.d.gpu;
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [8, 8], PITCH, true);
}

/// The engine's own program has no register for its light, but takes it from the heap by the number of its view. That is found all the same.
#[test]
fn light_that_the_program_takes_by_its_number_is_found() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut step) = tracing_by("traced fog, by number", 0xc7fe_ccae_4e01_e454, [NOTHING, SHOWS], 24) else { return };
    // (0.5, and 300 of blue without red.)
    let half = |x: u32, y: u32| if (x, y % 4) == (2, 0) { 0x0000_5cb0_3800_0000u64 } else { 0x0000_3800_3800_3800 };
    for (on, dot) in [(false, 0.0), (true, 0.5)] {
        put_texels(&step, 2, |x, y| half(x, y).to_le_bytes());
        dots::TEST.set(Some(on));
        let row = step.row(6, 2);
        dots::TEST.set(None);
        assert!((row[2].1 - dot).abs() < 0.002 && (row[3].1 - 0.5).abs() < 0.002, "{on}: {row:?}");
    }
    step.d.quiet();
}

/// The distance is the second of two numbers in the one picture and the only one in the other. By it a dot is as far away as what is on the right of the first
/// points, where it is darker; by the first of the two, or by one that is not there, it would get what is above it.
#[test]
fn a_dot_is_as_far_away_as_the_engine_says_in_either_picture() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut step) = tracing("fog and distances", 0xc7fe_ccae_4e01_e454, SHOWS) else { return };
    let far = |x: u32, y: u32| if (x, y % 4) == (2, 0) || x == 4 { 80f32 } else { 5.0 };
    put_texels(&step, 0, |x, y| (u64::from(5f32.to_bits()) | u64::from(far(x, y).to_bits()) << 32).to_le_bytes());
    put_texels(&step, 1, |x, y| far(x, y).to_le_bytes());
    dots::TEST.set(Some(true));
    let rows = traced(&mut step);
    dots::TEST.set(None);
    for (picture, lit) in [(0, 0.5), (2, 0.25)] {
        let is = |x: usize| lit * if x == 2 || x == 4 { 0.5 } else { 1.0 };
        assert!((0..8).all(|x| (rows[picture][x] - is(x)).abs() < 0.002), "picture {picture}: {:?}", rows[picture]);
    }
    step.d.quiet();
}

/// Where one of the two pictures is not as it has to be it stays as it is, and is named; the other has no dots all the same.
#[test]
fn one_picture_that_is_not_as_it_has_to_be_does_not_keep_the_dots_in_the_other() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut step) = tracing_by("half of the fog", 0xc7fe_ccae_4e01_e454, [TRACES, SHOWS], 28) else { return };
    dots::TEST.set(Some(true));
    let rows = traced(&mut step);
    step.run(0);
    // SAFETY: right behind the dispatch, on its thread.
    let said = unsafe { step.d.rec.undot_fog(Pipe::Compute) };
    dots::TEST.set(None);
    assert!((rows[0][2] - 0.5).abs() < 0.002 && rows[2][2] == 0.0, "{rows:?}");
    assert!(said.is_err_and(|why| why.contains("one of its two pictures")));
    step.d.quiet();
}

/// What the engine has just written is there for ours, and what ours wrote for what comes next: a barrier, one run for each picture, a barrier, and nothing else.
#[test]
fn taking_the_dots_out_stands_between_two_barriers() {
    use super::super::super::testgpu::{calls, watched};
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut step) = tracing("traced fog, barriers", 0xc7fe_ccae_4e01_e454, SHOWS) else { return };
    step.run(0);
    watched(&step.d.rec.list());
    calls();
    step.run(0);
    let engines = calls();
    dots::TEST.set(Some(true));
    step.run(0);
    dots::TEST.set(None);
    assert!(engines.ends_with('I'), "{engines}");
    assert_eq!(calls(), engines + "|DD|");
    step.d.quiet();
}

/// Light and clearness of one picture go together: here all of the fog has a dot, and what lies before glass is only as clear as one there.
#[test]
fn a_dot_of_one_picture_is_none_of_the_others() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let apart = TRACES.replace("near_light[p] = l * (before[p] > 10 ? 0.25 : 0.5)", "near_light[p] = 0.25");
    assert_ne!(apart, TRACES);
    let Some(mut step) = tracing_by("traced fog, apart", 0xc7fe_ccae_4e01_e454, [&apart, SHOWS], 24) else { return };
    dots::TEST.set(Some(true));
    let rows = traced(&mut step);
    dots::TEST.set(None);
    let third = [0, 1, 2, 3].map(|i| rows[i][2]);
    assert!(third.iter().zip([0.5, 0.25, 0.25, 0.5]).all(|(v, of)| (v - of).abs() < 0.002), "{third:?}");
    step.d.quiet();
}

/// Another of the 32 programs leaves its pictures to the last of them, and to a card that makes no dots nothing is done.
#[test]
fn lone_dots_are_looked_for_behind_the_last_tracing_program_alone() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut step) = tracing("other traced fog", 0x90f6_6a7c_e8cd_6085, SHOWS) else { return };
    dots::TEST.set(Some(true));
    let rows = traced(&mut step);
    dots::TEST.set(None);
    assert!(rows[0][2] == 0.0 && rows[1][2] == 1.0, "{rows:?}");
    step.d.quiet();
}

#[test]
fn water_is_gathered_behind_the_step_that_resolves_it() {
    // (Before the card, as the other tests take it: `testgpu::software_turn`.)
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if Gpu::seen().is_none() {
        return;
    }
    let textures = [
        (42, 4, 30, Some(6)),
        (34, 4, 31, Some(2)),
        (26, 4, 32, Some(13)),
        (28, 8, 33, Some(12)),
        (28, 8, 34, Some(10)),
        (41, 8, 35, Some(4)),
        (41, 8, 36, Some(86)),
        (42, 8, 18, None),
    ];
    let source = WATER.replace("UP", &format!("{}", direction([0.0, 0.8, 0.6])));
    let Some(mut step) = Step::new("water", 0x9a33_a94e_2820_9a2f, &source, &textures, &[(22, 0x3000)], &[(19, 0x1000), (129, 0x2000)]) else { return };
    let sight = axes(0.6, 0.0);
    let camera = constants(sight, [0.0, 0.0, 2.0], (sight, [0.0, 0.0, 2.0]));
    step.d.write(HIGH + 0x1000, &camera.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>());
    step.d.write(HIGH + 0x2000, &[0; 120]);
    step.d.write(HIGH + 0x3000, &[2f32, 1.0].map(f32::to_bits));
    assert!(step.row(7, 3).iter().all(|w| w.0 == 7));
    ask_water(true);
    let rows = [step.row(7, 3), step.row(7, 3)];
    ask_water(false);
    for row in rows {
        assert!(row.iter().all(|w| (red(w.0) - 4.0).abs() < 0.03), "{row:x?}");
    }
    assert!(step.row(7, 3).iter().all(|w| w.0 == 7));
    // Ray Reconstruction does it itself, but only where DLSS makes the pictures: chosen with another upscaler it leaves this one its work.
    let _rays = rr::MEASURES.lock().unwrap_or_else(|e| e.into_inner());
    let there = rr::there();
    rr::ask(true);
    rr::offered(Ok(()));
    ask_water(true);
    let own = step.row(7, 3);
    rr::made_by(false);
    let others = step.row(7, 3);
    rr::made_by(true);
    ask_water(false);
    rr::ask(false);
    rr::offered(there);
    assert!(own.iter().all(|w| w.0 == 7), "{own:x?}");
    assert!(others.iter().all(|w| (red(w.0) - 4.0).abs() < 0.03), "{others:x?}");
    step.d.quiet();
}
