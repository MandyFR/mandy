//! What the upscaler gets, read back; of pictures made by hand.
use super::super::generate::{self, plain as described};
use super::super::testgpu::{Gpu, committed};
use super::*;

const COLOUR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;

/// The pass has one past for the process: one test at a time.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn pitch(size: [u32; 2], texel: u32) -> u32 {
    (size[0] * texel).next_multiple_of(256)
}

/// A texture at home with these texels, one behind the other.
fn filled(gpu: &Gpu, size: [u32; 2], format: DXGI_FORMAT, texels: &[u8]) -> ID3D12Resource {
    let texel = texels.len() as u32 / (size[0] * size[1]);
    let (row, pitch) = ((size[0] * texel) as usize, pitch(size, texel));
    let to = generate::texture(&gpu.device, &described(size, format, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(pitch * size[1]), D3D12_RESOURCE_FLAG_NONE);
    let mut rows = vec![0u8; (pitch * size[1]) as usize];
    texels.chunks_exact(row).enumerate().for_each(|(y, from)| rows[y * pitch as usize..][..row].copy_from_slice(from));
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&to, &buffer, format, size, pitch, true);
    // (A copy leaves a texture where a copy writes.)
    // SAFETY: an open list, a texture that is there.
    gpu.run(|list| unsafe { super::super::fsr::generated::old(list, &[&to], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
    to
}

fn floats(gpu: &Gpu, size: [u32; 2], format: DXGI_FORMAT, texels: &[f32]) -> ID3D12Resource {
    filled(gpu, size, format, &texels.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())
}

/// How rough each point is, as the engine's texture has it.
fn faces(gpu: &Gpu, size: [u32; 2], rough: impl Fn(usize) -> f32) -> ID3D12Resource {
    let texels: Vec<u8> = (0..(size[0] * size[1]) as usize).flat_map(|i| [128, 128, 255, (rough(i) * 255.0).round() as u8]).collect();
    filled(gpu, size, FACES, &texels)
}

fn read(gpu: &Gpu, from: &ID3D12Resource, size: [u32; 2]) -> Vec<f32> {
    let pitch = pitch(size, 16);
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(pitch * size[1]), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(from, &buffer, COLOUR, size, pitch, false);
    let bytes = gpu.read_buffer(&buffer, 0, u64::from(pitch * size[1]));
    bytes.chunks_exact(pitch as usize).flat_map(|row| row[..size[0] as usize * 16].chunks_exact(4)).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

/// A picture of ours: nothing moves, its depth the larger the nearer.
fn of<'a>(colour: &'a ID3D12Resource, [depth, vectors, surface]: [&'a ID3D12Resource; 3], render: [u32; 2]) -> Picture<'a> {
    let (vectors_scale, vectors_at_output) = ([1.0; 2], false);
    Picture { colour: (colour, COLOUR), depth, vectors, surface, roughest: 0.5, render, vectors_scale, vectors_at_output, inverted: true, reset: false, pre_exposure: 1.0 }
}

/// A point that is suddenly a hundred times as bright is brought down to what was around it, and stays so a few pictures long at the most; the rest of the
/// picture, and a point as bright on what does not mirror or in the sky, is the engine's to the bit. Off, nothing is made.
#[test]
fn a_point_that_flashes_is_brought_down_and_nothing_else() {
    let _one = alone();
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [64, 32];
    // (Left of the middle it mirrors.)
    // (And the last is in the sky, whose roughness is what an earlier frame left there.)
    const FLASH: [usize; 3] = [10 * 64 + 20, 10 * 64 + 50, 2 * 64 + 20];
    let count = (SIZE[0] * SIZE[1]) as usize;
    let own = |flash: bool| -> Vec<f32> {
        let point = |i: usize| if flash && FLASH.contains(&i) { 30.0 } else { 0.2 + 0.01 * ((i % 64 * 3 + i / 64 * 5) % 7) as f32 };
        (0..count).flat_map(|i| [point(i), point(i) * 0.5, point(i) * 0.25, 1.0]).collect()
    };
    let [still, flashes] = [false, true].map(|flash| floats(&gpu, SIZE, COLOUR, &own(flash)));
    let depth = floats(&gpu, SIZE, DXGI_FORMAT_R32_FLOAT, &(0..count).map(|i| if i / 64 < 5 { 0.0 } else { 0.5 }).collect::<Vec<f32>>());
    let vectors = floats(&gpu, SIZE, DXGI_FORMAT_R32G32_FLOAT, &vec![0.0; 2 * count]);
    let surface = faces(&gpu, SIZE, |i| if i % 64 < 32 { 0.2 } else { 0.8 });
    let look = |colour: &ID3D12Resource| {
        let mut got = None;
        gpu.run(|list| got = record(&gpu.device, list, &of(colour, [&depth, &vectors, &surface], SIZE)));
        got.map(|got| read(&gpu, &got, SIZE))
    };
    ask(Some(false));
    assert!(look(&flashes).is_none(), "nothing is made");
    ask(None);
    for n in 0..5 {
        assert!(look(&still).expect("on by itself") == own(false), "picture {n} has no such point");
    }
    let at = 4 * FLASH[0];
    let got = look(&flashes).unwrap();
    let mut want = own(true);
    assert!(got[at] < 0.5 && got[at] > 0.2, "{}", got[at]);
    assert!((got[at + 1] / got[at] - 0.5).abs() < 1e-3 && got[at + 3] == 1.0, "its colour stays");
    want[at..at + 4].copy_from_slice(&got[at..at + 4]);
    assert!(got == want, "everything else is as it was");
    // A light that stays is let through after a few.
    let after: Vec<bool> = (0..6).map(|_| look(&flashes).unwrap()[at] == 30.0).collect();
    assert_eq!(after.iter().position(|&there| there), Some(rule::RELEASE as usize - 1), "{after:?}");
    ask(Some(false));
    assert!(look(&flashes).is_none());
    assert!(ALL.lock().unwrap().as_ref().is_some_and(|all| all.kept.is_none()) && LEFT.has_any());
    ask(None);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

// ---- A floor that mirrors, driven over ------------------------------------------------------------------------------------------------------

const SIZE: [u32; 2] = [384, 224];
/// Where that is in a picture of 1707x960, a street's: its lower half, somewhat left of the middle. The eye is 1.6 m above the floor.
const AT: [f32; 2] = [660.0, 540.0];
const MIDDLE: [f32; 2] = [853.5, 480.0];
const FOCAL: f32 = 1029.0;
const EYE: f32 = 1.6;

fn chance(a: u32, b: u32, c: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / 4_294_967_296.0
}

/// Two numbers round 0 that spread by 1.
fn spread(a: u32, b: u32, c: u32) -> f32 {
    (-2.0 * chance(a, b, c ^ 0x1111).max(1e-6).ln()).sqrt() * (std::f32::consts::TAU * chance(a, b, c ^ 0x2222)).cos()
}

/// Smooth spots, one to a unit.
fn spots(x: f32, y: f32, which: u32) -> f32 {
    let (cell, part) = ([x.floor(), y.floor()], [x - x.floor(), y - y.floor()].map(|t| t * t * (3.0 - 2.0 * t)));
    let corner = |dx: f32, dy: f32| chance((cell[0] + dx) as i32 as u32, (cell[1] + dy) as i32 as u32, which);
    let row = |dy: f32| corner(0.0, dy) * (1.0 - part[0]) + corner(1.0, dy) * part[0];
    row(0.0) * (1.0 - part[1]) + row(1.0) * part[1]
}

/// What is at a place of the picture without any noise: how bright, how far, and whether it mirrors. `gone`: how far the eye has come.
fn there(x: f32, y: f32, gone: f32) -> (f32, f32, bool) {
    // (Posts beside the way, which do not mirror.)
    for (n, far) in (0..8).map(|n| (n, 12.0 + 12.0 * n as f32 - gone)).filter(|(_, far)| *far > 2.0) {
        let (post, half) = (MIDDLE[0] - FOCAL * 0.9 / far, FOCAL * 0.15 / far);
        if (x - post).abs() < half && y < MIDDLE[1] + FOCAL * EYE / far {
            return (0.25 + 0.3 * spots((x - post) / half * 4.0 + 50.0, (y - MIDDLE[1]) * far / 30.0 + 50.0, 7 + n), far, false);
        }
    }
    let far = FOCAL * EYE / (y - MIDDLE[1]);
    let (across, along) = ((x - MIDDLE[0]) * far / FOCAL, far + gone);
    let ground = 0.1 + 0.1 * spots(across * 6.0 + 1000.0, along * 6.0, 1) + 0.05 * spots(across * 25.0 + 1000.0, along * 25.0, 2);
    // What it mirrors: far lights, which stay where they are in the picture however the floor goes by, and lamps that come nearer.
    let mut light = 0.08 + 0.05 * spots(x / 60.0, 3.0, 5);
    for (n, (at, wide, bright)) in [(700.0f32, 9.0f32, 0.9f32), (800.0, 20.0, 0.5), (905.0, 6.0, 1.6), (1010.0, 14.0, 0.8)].into_iter().enumerate() {
        let off = (x + 3.0 * (spots(y / 9.0, n as f32 * 7.0, 9) - 0.5) - at) / wide;
        light += bright * (-off * off).exp();
    }
    for (n, lamp) in (0..12).map(|n| (n, 10.0 + 9.0 * n as f32 - gone)).filter(|(_, lamp)| *lamp > 3.0) {
        let side = if n % 2 == 0 { 2.0 } else { -2.0 };
        let off = [(x - MIDDLE[0] - FOCAL * side / lamp) / (FOCAL * 0.1 / lamp).max(1.5), (y - MIDDLE[1] - FOCAL * 5.0 / lamp) / (FOCAL * 1.6 / lamp).max(4.0)];
        light += 2.0 * (-off[0] * off[0] - off[1] * off[1]).exp();
    }
    (ground + light, far, true)
}

struct Shown {
    clean: Vec<f32>,
    grainy: Vec<f32>,
    depth: Vec<f32>,
    moved: Vec<f32>,
    mirrors: Vec<bool>,
}

/// Picture `n` of the way, `step` metres each. Its noise is what one ray for two by two points leaves: each such cell off by `grain`, and one in `1 / sparks`
/// of them with a spark of 2.5 to 8.5 times the light, whose rim is on the cells beside it.
fn shown(n: u32, step: f32, grain: f32, sparks: f32) -> Shown {
    let [wide, high] = SIZE;
    let gone = step * n as f32;
    let part = |mut i: u32, base: u32| {
        let (mut f, mut r) = (1.0, 0.0);
        while i > 0 {
            f /= base as f32;
            r += f * (i % base) as f32;
            i /= base;
        }
        r - 0.5
    };
    let shake = [part(n % 18 + 1, 2), part(n % 18 + 1, 3)];
    let spark = |x: i32, y: i32| {
        let (x, y) = (x as u32, y as u32);
        if chance(x, y, 4 * n + 1) < sparks { 2.5 + 6.0 * chance(x, y, 4 * n + 2).powi(2) } else { 0.0 }
    };
    let row = |y: u32| -> Vec<(f32, f32, f32, [f32; 2], bool)> {
        let point = |x: u32| {
            let at = [AT[0] + x as f32 + 0.5 + shake[0], AT[1] + y as f32 + 0.5 + shake[1]];
            let (clean, far, mirrors) = there(at[0], at[1], gone);
            let before = far / (far + step) - 1.0;
            let mut off = 1.0;
            if mirrors {
                off += grain * (0.8 * spread(x / 2, y / 2, 8 * n + 3) + 0.4 * spread(x, y, 8 * n + 4));
                for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                    off += [1.0, 0.17, 0.08][(dx * dx + dy * dy) as usize] * spark((x / 2) as i32 + dx, (y / 2) as i32 + dy);
                }
            }
            (clean, clean * off.max(0.15), 0.1 / far, [(at[0] - MIDDLE[0]) * before, (at[1] - MIDDLE[1]) * before], mirrors)
        };
        (0..wide).map(point).collect()
    };
    let all: Vec<_> = std::thread::scope(|s| {
        let parts: Vec<_> = (0..8).map(|k| s.spawn(move || (high * k / 8..high * (k + 1) / 8).flat_map(row).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap()).collect()
    });
    Shown {
        clean: all.iter().map(|p| p.0).collect(),
        grainy: all.iter().map(|p| p.1).collect(),
        depth: all.iter().map(|p| p.2).collect(),
        moved: all.iter().flat_map(|p| p.3).collect(),
        mirrors: all.iter().map(|p| p.4).collect(),
    }
}

/// Of the points that mirror: those more than twice as bright as without noise (in a thousand), how far off all are, and by how much that changes from one
/// picture to the next where the same place of the floor is (both in hundredths), and what light is left.
#[derive(Clone, Copy, Debug, Default)]
struct Grain {
    sparks: f64,
    off: f64,
    flickers: f64,
    light: f64,
}

fn grain(way: &[Shown], got: &[Vec<f32>]) -> Grain {
    let [wide, high] = SIZE.map(|n| n as usize);
    let (mut all, mut pairs) = (0.0f64, 0.0f64);
    let mut sum = Grain::default();
    let mut clean = 0.0;
    // (The first pictures have no past yet.)
    for n in 12..way.len() {
        let off = |n: usize, i: usize| f64::from(got[n][i] / way[n].clean[i]) - 1.0;
        for i in (4..high - 4).flat_map(|y| (4..wide - 4).map(move |x| y * wide + x)).filter(|&i| way[n].mirrors[i]) {
            let now = off(n, i);
            all += 1.0;
            sum.sparks += f64::from(u8::from(now > 1.0));
            sum.off += now * now;
            sum.light += f64::from(got[n][i]);
            clean += f64::from(way[n].grainy[i]);
            let was = [(i % wide) as f32 + way[n].moved[2 * i], (i / wide) as f32 + way[n].moved[2 * i + 1]].map(f32::round);
            if was[0] >= 0.0 && was[1] >= 0.0 && was[0] < wide as f32 && was[1] < high as f32 {
                let then = was[1] as usize * wide + was[0] as usize;
                if way[n - 1].mirrors[then] {
                    pairs += 1.0;
                    sum.flickers += (now - off(n - 1, then)).powi(2);
                }
            }
        }
    }
    Grain { sparks: sum.sparks * 1e3 / all, off: (sum.off / all).sqrt() * 1e2, flickers: (sum.flickers / pairs / 2.0).sqrt() * 1e2, light: sum.light / clean }
}

/// The grain in what a floor mirrors, while the eye stands and while it goes at the speeds of a walk and of a car: far less of it is left, as much light
/// nearly, and nothing that does not mirror is touched. And a floor without any noise stays what it is.
#[test]
fn reflections_are_calmer_still_and_moving() {
    let _one = alone();
    let Some(gpu) = Gpu::get() else { return };
    ask(None);
    let mut wrong = Vec::new();
    println!("                         more than twice as bright   off by        flickers by     light left   clean: changed by");
    for (what, step, noise, sparks, left) in
        [("stands", 0.0, 0.11, 0.005, [0.6, 0.6]), ("0.3 m a picture", 0.3, 0.15, 0.01, [0.7, 0.6]), ("0.8 m a picture", 0.8, 0.2, 0.015, [0.8, 0.6]), ("1.6 m a picture", 1.6, 0.2, 0.015, [0.85, 0.65])]
    {
        let way: Vec<Shown> = (0..30).map(|n| shown(n, step, noise, sparks)).collect();
        let run = |grainy: bool| -> Vec<Vec<f32>> {
            let through = |(n, s): (usize, &Shown)| {
                let light = if grainy { &s.grainy } else { &s.clean };
                let colour = floats(&gpu, SIZE, COLOUR, &light.iter().flat_map(|&v| [v, v, v, 1.0]).collect::<Vec<f32>>());
                let depth = floats(&gpu, SIZE, DXGI_FORMAT_R32_FLOAT, &s.depth);
                let vectors = floats(&gpu, SIZE, DXGI_FORMAT_R32G32_FLOAT, &s.moved);
                let surface = faces(&gpu, SIZE, |i| if s.mirrors[i] { 0.2 } else { 0.8 });
                let mut got = None;
                // (However slow this program is made: the past counts for a quarter of a second.)
                if let Some(kept) = ALL.lock().unwrap().as_mut().and_then(|all| all.kept.as_mut()) {
                    kept.last = Some(Instant::now());
                }
                gpu.run(|list| got = record(&gpu.device, list, &Picture { reset: n == 0, ..of(&colour, [&depth, &vectors, &surface], SIZE) }));
                let got: Vec<f32> = read(&gpu, &got.expect("a picture"), SIZE).into_iter().step_by(4).collect();
                let changed = (0..got.len()).filter(|&i| !s.mirrors[i] && got[i].to_bits() != light[i].to_bits()).count();
                assert_eq!(changed, 0, "{what}, picture {n}: points that do not mirror");
                got
            };
            way.iter().enumerate().map(through).collect()
        };
        let before = grain(&way, &way.iter().map(|s| s.grainy.clone()).collect::<Vec<_>>());
        let after = grain(&way, &run(true));
        let clean = run(false);
        let (mut harm, mut points) = (0.0f64, 0.0f64);
        for (s, got) in way.iter().zip(&clean).skip(12) {
            for i in (0..got.len()).filter(|&i| s.mirrors[i]) {
                harm += f64::from((got[i] / s.clean[i] - 1.0).abs());
                points += 1.0;
            }
        }
        let harm = harm / points * 1e2;
        println!(
            "{what:<16} {:>12.1} -> {:>5.1} in 1000  {:>5.1} -> {:>4.1} %  {:>5.1} -> {:>4.1} %  {:>8.3}  {harm:>12.3} %",
            before.sparks, after.sparks, before.off, after.off, before.flickers, after.flickers, after.light
        );
        let fewer = after.sparks < left[0] * before.sparks && after.off < left[1] * before.off && after.flickers < left[1] * before.flickers;
        if !fewer || after.light < 0.9 || harm > 0.5 {
            wrong.push(what);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A mirrored lamp of a few points that goes by while the eye turns stays as bright as it is.
#[test]
fn a_small_light_that_goes_by_stays() {
    let _one = alone();
    let Some(gpu) = Gpu::get() else { return };
    ask(None);
    const SIZE: [u32; 2] = [128, 64];
    const TURN: f32 = 0.37;
    let count = (SIZE[0] * SIZE[1]) as usize;
    let depth = floats(&gpu, SIZE, DXGI_FORMAT_R32_FLOAT, &vec![0.0005; count]);
    let vectors = floats(&gpu, SIZE, DXGI_FORMAT_R32G32_FLOAT, &[-TURN, 0.0].repeat(count));
    let surface = faces(&gpu, SIZE, |_| 0.1);
    let mut too_dark = false;
    for (wide, least) in [(4.0f32, 0.97), (2.5, 0.6)] {
        let (mut own, mut left) = (0.0, 0.0);
        for n in 0..40 {
            let light: Vec<f32> = (0..count)
                .map(|i| {
                    let (x, y) = ((i % 128) as f32 + 0.5 - TURN * n as f32, (i / 128) as f32 + 0.5);
                    let near = |v: f32| (v.rem_euclid(16.0) - 8.0).abs() < wide / 2.0;
                    if near(x) && near(y) { 3.0 } else { 0.05 }
                })
                .collect();
            let colour = floats(&gpu, SIZE, COLOUR, &light.iter().flat_map(|&v| [v, v, v, 1.0]).collect::<Vec<f32>>());
            let mut got = None;
            gpu.run(|list| got = record(&gpu.device, list, &Picture { reset: n == 0, ..of(&colour, [&depth, &vectors, &surface], SIZE) }));
            let got = read(&gpu, &got.expect("a picture"), SIZE);
            for i in (0..count).filter(|i| n >= 12 && (8..56).contains(&(i / 128)) && (8..120).contains(&(i % 128))) {
                own += f64::from(light[i] - 0.05);
                left += f64::from(got[4 * i] - 0.05);
            }
        }
        println!("a lamp of {wide} points: {:.3} of its light is left", left / own);
        too_dark |= left / own < least;
    }
    assert!(!too_dark);
}

/// What the card takes for it, at the size DLSS gets for 1440p in Quality. (Printed; what it may be at the most is no test's.)
#[test]
fn what_it_costs() {
    let _one = alone();
    let Some(gpu) = Gpu::get() else { return };
    ask(None);
    const SIZE: [u32; 2] = [1707, 960];
    let count = (SIZE[0] * SIZE[1]) as usize;
    // (Half floats, as the engine's: 0.25 to 4, and one in a hundred 32 and more.)
    let light = |i: usize, n: u32| {
        let r = chance(i as u32, n, 3);
        (if r > 0.99 { 0x5000u16 } else { 0x3400 }) + (r * 4095.0) as u16
    };
    let pictures: Vec<_> = (0..2)
        .map(|n| filled(&gpu, SIZE, DXGI_FORMAT_R16G16B16A16_FLOAT, &(0..count).flat_map(|i| [light(i, n), light(i, n), light(i, n), 0x3C00]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>()))
        .collect();
    let depth = floats(&gpu, SIZE, DXGI_FORMAT_R32_FLOAT, &(0..count).map(|i| 0.001 + 0.0001 * (i / 1707) as f32).collect::<Vec<f32>>());
    let vectors = filled(&gpu, SIZE, DXGI_FORMAT_R16G16_FLOAT, &[0x4100u16, 0x3E00].repeat(count).iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    let times = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 16, D3D12_RESOURCE_FLAG_NONE);
    let heap = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 };
    let mut queries: Option<ID3D12QueryHeap> = None;
    // SAFETY: a plain creation, and a plain question of the queue.
    let rate = unsafe {
        gpu.device.CreateQueryHeap(&heap, &mut queries).unwrap();
        gpu.queue.GetTimestampFrequency().unwrap() as f64
    };
    let queries = queries.unwrap();
    for (what, mirrors) in [("all of it mirrors", 1), ("a third of it", 3), ("nothing", usize::MAX)] {
        let surface = faces(&gpu, SIZE, |i| if mirrors < 9 && i % 1707 / 64 % mirrors == 0 { 0.2 } else { 0.8 });
        let mut took: Vec<f64> = (0..240)
            .map(|n| {
                gpu.run(|list| {
                    let of = Picture { colour: (&pictures[n % 2], DXGI_FORMAT_R16G16B16A16_FLOAT), ..of(&pictures[0], [&depth, &vectors, &surface], SIZE) };
                    // SAFETY: an open list, queries and a buffer with room for both.
                    unsafe {
                        list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                        record(&gpu.device, list, &of).expect("a picture");
                        list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                        list.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
                    }
                });
                let t: Vec<u64> = gpu.read_buffer(&times, 0, 16).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                (t[1] - t[0]) as f64 / rate * 1e3
            })
            .skip(40)
            .collect();
        took.sort_by(f64::total_cmp);
        println!("1707x960, {what}: {:.3} ms in the middle, {:.3} at the least, {:.3} of ten nine", took[took.len() / 2], took[0], took[took.len() * 9 / 10]);
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn what_is_no_roughness_is_not_taken_for_one() {
    assert_eq!([0.0, -1.0, 0.25, 0.6, 0.9, 1.5, f32::NAN, 1e30].map(rough), [ROUGH, ROUGH, 0.25, ROUGH, ROUGH, ROUGH, ROUGH, ROUGH]);
}
