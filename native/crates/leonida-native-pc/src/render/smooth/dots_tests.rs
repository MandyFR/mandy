//! The pass by itself, on the card, over pictures made up as the engine traces them.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::super::super::passes::{Is, turn};
use super::super::super::testgpu::{Gpu, committed};
use super::super::super::textures::Textures;
use super::super::tests::ONE;
use super::*;

/// Not whole tiles: the last of a row has four points across, and the last row of them two rows.
const SIZE: [u32; 2] = [92, 46];
const PITCH: u32 = 1024;

/// What was traced at a point: its light, how much is seen through it (of 1023, three times the same), and how far away it is what stands there.
type Point = ([f32; 3], u32, f32);
const FOG: Point = ([0.5, 0.625, 0.75], 500, 80.0);
const WALL: Point = ([0.0625, 0.0625, 0.078125], 1000, 5.0);
/// The three ways the first points of a tile may be counted: the third alone, as it was seen; four in a row; two by two.
const LANES: [fn(u32, u32) -> bool; 3] = [|x, y| (x, y) == (2, 0), |x, y| x < 4 && y == 0, |x, y| x < 2 && y < 2];

fn half(v: f32) -> u16 {
    match v {
        _ if v.is_nan() => 0x7e00,
        _ if v > 65504.0 => 0x7c00,
        _ if v < 2f32.powi(-14) => 0,
        _ => ((v.to_bits() >> 13) - (112 << 10)) as u16,
    }
}

/// The traced picture, to the bit: the light of every point, and what is seen through it.
type Bits = Vec<(u64, u32)>;

/// A card, and textures as the engine traces into them: `whole` for all of the fog, else for what lies before something seen through.
struct Traced {
    gpu: Gpu,
    textures: [Arc<Tex>; 3],
    whole: bool,
}

impl Traced {
    fn new(whole: bool) -> Option<Traced> {
        let gpu = Gpu::get()?;
        let all = Textures::new(&gpu.device).unwrap();
        let textures = [(0x100, if whole { 16 } else { 41 }), (0x200, 10), (0x300, 24)]
            .map(|(object, format)| all.of(object, &[3, 0, 0, 0, SIZE[0], 0, SIZE[1], 1 | 1 << 16, format, 1, 0, 0, 5, 0]).unwrap());
        Some(Traced { gpu, textures, whole })
    }

    fn fill<const N: usize>(&self, tex: &Tex, texel: impl Fn(u32, u32) -> [u8; N]) {
        let mut rows = vec![0u8; (PITCH * SIZE[1]) as usize];
        for (x, y) in points() {
            rows[(y * PITCH) as usize + x as usize * N..][..N].copy_from_slice(&texel(x, y));
        }
        let buffer = committed(&self.gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        self.gpu.write_buffer(&buffer, 0, &rows);
        self.gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), SIZE, PITCH, true);
    }

    fn bits(&self) -> Bits {
        let [light, clear] = [1, 2].map(|i| {
            let tex = &self.textures[i];
            let buffer = committed(&self.gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
            self.gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), SIZE, PITCH, false);
            self.gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into())
        });
        let at = |x: u32, y: u32, bytes: u32| (y * PITCH + x * bytes) as usize;
        let light = |x, y| u64::from_le_bytes(light[at(x, y, 8)..][..8].try_into().unwrap());
        let clear = |x, y| u32::from_le_bytes(clear[at(x, y, 4)..][..4].try_into().unwrap());
        points().map(|(x, y)| (light(x, y), clear(x, y))).collect()
    }

    /// The picture before the pass and behind it.
    fn run(&self, of: &dyn Fn(u32, u32) -> Point) -> [Bits; 2] {
        let [far, light, clear] = &self.textures;
        if self.whole {
            // (The first number of the two is no distance: the engine keeps there which of the picture's points it stands for.)
            let two = |a: f32, b: f32| u64::from(a.to_bits()) | u64::from(b.to_bits()) << 32;
            self.fill(far, |x, y| two(((x + y) % 4) as f32, of(x, y).2).to_le_bytes());
        } else {
            self.fill(far, |x, y| of(x, y).2.to_le_bytes());
        }
        self.fill(light, |x, y| {
            let [r, g, b] = of(x, y).0.map(half);
            // (The last number is nobody's, and comes along.)
            [r, g, b, (x % 7) as u16].iter().rev().fold(0, |all, &v| all << 16 | u64::from(v)).to_le_bytes()
        });
        self.fill(clear, |x, y| (of(x, y).1 * 0x10_0401).to_le_bytes());
        let before = self.bits();
        let desc = heap_of(3);
        // SAFETY: views of textures of this test's, in a heap that lives until the list has run.
        unsafe {
            let device = &self.gpu.device;
            let heap: ID3D12DescriptorHeap = device.CreateDescriptorHeap(&desc).unwrap();
            let step = device.GetDescriptorHandleIncrementSize(desc.Type) as usize;
            let of = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + i * step };
            device.CreateShaderResourceView(&far.resource, None, of(0));
            [light, clear].iter().zip(1..).for_each(|(t, i)| device.CreateUnorderedAccessView(&t.resource, None, None, of(i)));
            let views = [0, 1, 2].map(|i| D3D12_GPU_DESCRIPTOR_HANDLE { ptr: heap.GetGPUDescriptorHandleForHeapStart().ptr + i * step as u64 });
            self.gpu.run(|list| {
                list.SetDescriptorHeaps(&[Some(heap.clone())]);
                turn(list, &far.resource, Is::Home, Is::Read);
                [light, clear].iter().for_each(|t| turn(list, &t.resource, Is::Home, Is::Written));
                record(device, list, views, &PICTURES[usize::from(!self.whole)], SIZE).unwrap();
                turn(list, &far.resource, Is::Read, Is::Home);
                [light, clear].iter().for_each(|t| turn(list, &t.resource, Is::Written, Is::Home));
            });
        }
        [before, self.bits()]
    }

    fn quiet(&self) {
        assert!(self.gpu.complaints().is_empty(), "{:?}", self.gpu.complaints());
    }
}

fn heap_of(views: u32) -> D3D12_DESCRIPTOR_HEAP_DESC {
    let flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: views, Flags: flags, NodeMask: 0 }
}

fn points() -> impl Iterator<Item = (u32, u32)> {
    (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y)))
}

/// Where the two differ.
fn changed(a: &Bits, b: &Bits) -> Vec<(u32, u32)> {
    points().zip(a.iter().zip(b)).filter(|(_, (a, b))| a != b).map(|(p, _)| p).collect()
}

/// `of` with those points of every tile spoiled, each kind of wrong that is blue by its green.
fn spoiled(lanes: fn(u32, u32) -> bool, kind: usize, of: impl Fn(u32, u32) -> Point) -> impl Fn(u32, u32) -> Point {
    move |x, y| {
        let (c, through, far) = of(x, y);
        match kind {
            _ if !lanes(x % 8, y % 4) => (c, through, far),
            0 => ([c[0], c[1], c[2] * 300.0], through, far),
            1 => ([0.0, 0.0, c[2]], 100, far),
            2 => ([f32::NAN; 3], 1023, far),
            _ => ([c[0], c[1], f32::INFINITY], 0, far),
        }
    }
}

/// What the pass leaves of the light: all but the last number, which is not made up for a dot but comes from the point it is copied from.
fn seen(bits: &Bits) -> Vec<(u64, u32)> {
    bits.iter().map(|(l, c)| (l & 0xffff_ffff_ffff, *c)).collect()
}

/// A lane that is spoiled in every tile, up to the picture's edges, in fog that is the same everywhere: it gets what is beside it, light and clearness, in
/// both of the traced pictures, and that is the clean volume to the bit.
#[test]
fn a_spoiled_lane_of_a_made_up_volume_gets_what_is_beside_it() {
    let _one = super::super::held(&ONE);
    for whole in [true, false] {
        let Some(t) = Traced::new(whole) else { return };
        let [_, clean] = t.run(&|_, _| FOG);
        for (lanes, kind) in (0..3).flat_map(|lanes| (0..4).map(move |kind| (lanes, kind))) {
            let [before, after] = t.run(&spoiled(LANES[lanes], kind, |_, _| FOG));
            assert!(seen(&before) != seen(&clean), "nothing was spoiled");
            assert!(seen(&after) == seen(&clean), "whole {whole}, lanes {lanes}, kind {kind}: {:?}", changed(&after, &clean));
        }
        t.quiet();
    }
}

/// In fog that changes from point to point a dot gets what one of the 16 around the first points of its tile has, light and clearness together; so it is as far
/// from what it was before it was spoiled as that one is. Nothing else changes.
#[test]
fn in_fog_that_changes_a_dot_gets_what_a_point_beside_it_has() {
    let _one = super::super::held(&ONE);
    let Some(t) = Traced::new(true) else { return };
    let uneven = |x: u32, y: u32| {
        let part = ((x * 73 + y * 179) % 97) as f32 / 97.0;
        ([0.5 + 0.125 * part, 0.625 - 0.125 * part, 0.75 + 0.002 * y as f32], 500 + (x * 7 + y * 31) % 90, 80.0 + part)
    };
    let [_, clean] = t.run(&uneven);
    let clean = seen(&clean);
    for (lanes, kind) in (0..3).flat_map(|lanes| (0..4).map(move |kind| (lanes, kind))) {
        let [_, after] = t.run(&spoiled(LANES[lanes], kind, uneven));
        for ((x, y), is) in points().zip(seen(&after)) {
            let (left, top) = (x / 8 * 8, y / 4 * 4);
            let around = (0..4).flat_map(|j| (0..6).map(move |i| (i, j))).filter(|&(i, j)| !((1..5).contains(&i) && (1..3).contains(&j)));
            let of = |(i, j): (u32, u32)| Some(((left + i).checked_sub(1)?, (top + j).checked_sub(1)?)).filter(|p| p.0 < SIZE[0] && p.1 < SIZE[1]);
            let right = if LANES[lanes](x % 8, y % 4) { around.filter_map(of).any(|(x, y)| clean[(y * SIZE[0] + x) as usize] == is) } else { clean[(y * SIZE[0] + x) as usize] == is };
            assert!(right, "lanes {lanes}, kind {kind}, at {x} {y}");
        }
    }
    t.quiet();
}

/// Where a wall stands before the fog, at every place of its edge in a tile: a dot gets what is about as far away as it is itself, not what is behind
/// or before it.
#[test]
fn a_dot_beside_an_edge_gets_what_is_on_its_own_side() {
    let _one = super::super::held(&ONE);
    let Some(t) = Traced::new(true) else { return };
    for across in [false, true] {
        for edge in 16..24 {
            let wall = |x: u32, y: u32| if if across { y } else { x } < edge { WALL } else { FOG };
            let [_, clean] = t.run(&wall);
            let [before, after] = t.run(&spoiled(LANES[0], 0, wall));
            assert!(before != after && seen(&after) == seen(&clean), "an edge at {edge}, across {across}: {:?}", changed(&after, &clean));
        }
    }
    t.quiet();
}

/// Before the sky all are as far away: of those around it a dot gets the nearest, not one three points off. Here the light grows from the left to the right.
#[test]
fn in_the_sky_a_dot_gets_the_nearest_of_those_around_it() {
    let _one = super::super::held(&ONE);
    let Some(t) = Traced::new(true) else { return };
    for far in [2e4, 3e9, f32::INFINITY] {
        let sky = |x: u32, _: u32| ([0.25 + x as f32 / 256.0, 0.5, 0.625 + x as f32 / 256.0], 300 + 5 * x, far);
        let [_, clean] = t.run(&sky);
        let [before, after] = t.run(&spoiled(LANES[0], 0, sky));
        // (In the first row there is nothing above.)
        let others: Vec<_> = points().zip(seen(&after).iter().zip(seen(&clean))).filter(|((_, y), (a, b))| *y > 0 && **a != *b).map(|(p, _)| p).collect();
        assert!(before != after && others.is_empty(), "{far}: {others:?}");
    }
    t.quiet();
}

/// Fog without dots is what it was, to the bit: with every point another one and up to six times as blue as the next, and with beams of nothing but blue
/// one point wide, whichever way they go.
#[test]
fn a_clean_volume_is_not_changed_by_a_bit() {
    let _one = super::super::held(&ONE);
    let grain = |x: u32, y: u32| (x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca6b)).wrapping_mul(0xc2b2_ae35) >> 16;
    let noise = move |x: u32, y: u32| {
        let of = |n: u32| 0.25 + (grain(x + 100 * n, y) % 512) as f32 / 1024.0;
        ([of(0), of(1), of(2) * 2.0], grain(y, x) % 1024, 5.0 + (grain(x, y + 99) % 100) as f32)
    };
    let beams: [(&str, fn(u32, u32) -> bool); 5] = [
        ("none", |_, _| false),
        ("down", |x, _| x % 8 == 2),
        ("along", |_, y| y % 4 == 0),
        ("falling", |x, y| x % 16 == y % 16),
        ("rising", |x, y| (x + y) % 16 == 2),
    ];
    for whole in [true, false] {
        let Some(t) = Traced::new(whole) else { return };
        for (which, beam) in beams {
            let [before, after] = t.run(&|x, y| {
                let (c, through, far) = noise(x, y);
                (if beam(x, y) { [0.0, 0.0, 40.0] } else { c }, through, far)
            });
            assert!(before == after, "whole {whole}, beams {which}: {:?}", changed(&before, &after));
        }
        t.quiet();
    }
}

/// The rule's own danger, a real light that is small and blue: how many of the 32 places in a tile put a light of so many points out. It has to lie in the
/// first four by two points of a tile with all of it, and be more than eight times as blue as all that is around them; then the whole of it goes.
#[test]
fn a_small_blue_light_goes_only_with_all_of_it_inside_the_first_points() {
    let _one = super::super::held(&ONE);
    let Some(t) = Traced::new(true) else { return };
    let gone = |[wide, high]: [u32; 2], light: [f32; 3]| {
        let night = ([0.0625, 0.0625, 0.0625], 900, 200.0);
        (0..32).filter(|at| {
            let (left, top) = (32 + at % 8, 16 + at / 8);
            let lamp = |x: u32, y: u32| (left..left + wide).contains(&x) && (top..top + high).contains(&y);
            let [before, after] = t.run(&|x, y| if lamp(x, y) { (light, 900, 200.0) } else { night });
            let touched = changed(&before, &after);
            assert!(touched.is_empty() || touched.len() as u32 == wide * high, "{wide} by {high} at {at}: a part of it, {touched:?}");
            !touched.is_empty()
        })
        .count()
    };
    const NEON: [f32; 3] = [0.0625, 0.0625, 8.0];
    for (size, places) in [([1, 1], 8), ([2, 2], 3), ([4, 1], 2), ([4, 2], 1), ([5, 1], 0), ([1, 3], 0), ([5, 3], 0)] {
        assert_eq!(gone(size, NEON), places, "{size:?}");
    }
    // Not so blue, or as bright in another colour: it stays wherever it is.
    for light in [[0.0625, 0.0625, 0.46875], [8.0, 8.0, 8.0], [8.0, 0.0625, 0.0625], [8.0, 4.0, 0.0], [0.0625, 4.0, 4.0], [1.0, 1.0, 8.0]] {
        assert_eq!(gone([1, 1], light), 0, "{light:?}");
    }
    // Only blue against green is asked. So what has hardly any green goes too, whatever its red: pink, and red with a little blue, in the fog of a night.
    let of_the_night = |light: [f32; 3]| {
        let night = ([0.002, 0.003, 0.004], 950, 150.0);
        let [before, after] = t.run(&|x, y| if (x, y) == (34, 16) { (light, 950, 150.0) } else { night });
        !changed(&before, &after).is_empty()
    };
    assert!(of_the_night([1.0, 0.01, 0.35]) && of_the_night([1.0, 0.0, 0.05]) && of_the_night([0.01, 0.01, 1.0]));
    assert!(!of_the_night([1.0, 0.05, 0.4]) && !of_the_night([1.0, 0.3, 0.05]) && !of_the_night([1.0, 1.0, 1.0]));
    t.quiet();
}

/// Blue light in the fog of a night that falls off around its middle as a lamp's does: from half a point on it stays to the bit, wherever in a tile it is, and
/// also between two points; but for the picture's first row, where nothing lies above it. (Lamps are added behind this.)
#[test]
fn blue_light_that_fades_out_stays() {
    let _one = super::super::held(&ONE);
    let Some(t) = Traced::new(true) else { return };
    for (wide, strong) in [0.5f32, 1.0, 2.0, 4.0].into_iter().flat_map(|w| [0.25f32, 4.0, 400.0].map(|s| (w, s))) {
        for at in 0..32 {
            let [left, top] = [32.0 + (at % 8) as f32 + if at % 3 == 0 { 0.5 } else { 0.0 }, 16.0 + (at / 8) as f32 + if at % 5 == 0 { 0.5 } else { 0.0 }];
            let [before, after] = t.run(&|x, y| {
                let far = (x as f32 - left).powi(2) + (y as f32 - top).powi(2);
                let light = strong / (1.0 + far / (wide * wide));
                ([0.002, 0.003 + 0.05 * light, 0.004 + light], 950, 150.0)
            });
            assert!(before == after, "{wide} points wide, {strong} strong, at {left} {top}: {:?}", changed(&before, &after));
        }
    }
    t.quiet();
}

/// Where there is no distance nothing was traced: such a point is left alone, and none is taken from it; nor from one whose light is no number.
#[test]
fn what_was_not_traced_is_left_alone_and_nothing_is_taken_from_it() {
    let _one = super::super::held(&ONE);
    for whole in [true, false] {
        let Some(t) = Traced::new(whole) else { return };
        let nowhere: Point = ([0.0, 0.0, 9.0], 77, f32::from_bits(u32::MAX));
        let [before, after] = t.run(&spoiled(LANES[1], 0, |_, _| nowhere));
        assert!(before == after, "whole {whole}: {:?}", changed(&before, &after));
        // One that has none itself, in fog that has.
        let [before, after] = t.run(&|x, y| if LANES[1](x % 8, y % 4) { nowhere } else { FOG });
        assert!(before == after, "whole {whole}: {:?}", changed(&before, &after));
        // Beyond the picture's edges there is nothing either: something very near in the corner gets the fog behind it, not the black of nowhere.
        let near = |x: u32, y: u32| if x < 4 && y < 2 { (WALL.0, WALL.1, 0.5) } else { FOG };
        let [_, after] = t.run(&|x, y| if (x, y) == (2, 0) { ([0.5, 0.625, 300.0], 3, 0.5) } else { near(x, y) });
        assert_eq!(seen(&after)[2], seen(&after)[4], "whole {whole}: in the corner");
        // Of all around the first points one alone is something: on the left of them or below, and where none is there is nothing to take.
        for (which, there) in [("left", [-1, 0]), ("below", [3, 2]), ("above", [0, -1])] {
            for (what, other) in [("nowhere", nowhere), ("no light", ([f32::NAN; 3], 77, 80.0)), ("endless light", ([0.5, 0.625, f32::INFINITY], 77, 80.0))] {
                let one = |x: u32, y: u32| (x as i32 - 40, y as i32 - 20) == (there[0], there[1]);
                let block = |x: u32, y: u32| (40..44).contains(&x) && (20..22).contains(&y);
                let [_, after] = t.run(&|x, y| match (x, y) {
                    (42, 20) => ([0.5, 0.625, 300.0], 3, 80.0),
                    _ if block(x, y) || one(x, y) => FOG,
                    _ => other,
                });
                let at = |x: u32, y: u32| seen(&after)[(y * SIZE[0] + x) as usize];
                assert_eq!(at(42, 20), at((40 + there[0]) as u32, (20 + there[1]) as u32), "whole {whole}, {which} is there, the others {what}");
            }
        }
        t.quiet();
    }
}

/// Behind the last of the programs that trace this light, and no other; and only over pictures that are as they have to be.
#[test]
fn the_place_and_the_pictures_are_the_engines() {
    assert!(after(0xc7fe_ccae_4e01_e454));
    // (The rain's, one of the lamps', and the one that puts the frame's fog together.)
    assert!([0x90f6_6a7c_e8cd_6085, 0x6697_dff1_5287_e544, 0x982f_3ccc_d5c0_4294].iter().all(|&other| !after(other)));
    let _one = super::super::held(&ONE);
    let (Some(whole), Some(before)) = (Traced::new(true), Traced::new(false)) else { return };
    for (t, picture) in [(&whole, &PICTURES[0]), (&before, &PICTURES[1])] {
        let [far, light, clear] = &t.textures;
        assert_eq!(fits(far, light, clear, picture), Ok(SIZE));
        assert!(fits(far, clear, light, picture).is_err_and(|why| why.contains("formats")));
    }
    let [far, light, clear] = &whole.textures;
    assert!(fits(far, light, clear, &PICTURES[1]).is_err_and(|why| why.contains("formats")), "the other picture's distance");
    let small = Textures::new(&whole.gpu.device).unwrap().of(0x400, &[3, 0, 0, 0, 48, 0, 23, 1 | 1 << 16, 24, 1, 0, 0, 5, 0]).unwrap();
    assert!(fits(far, light, &small, &PICTURES[0]).is_err_and(|why| why.contains("[48, 23]")));
}

/// What is not as it is known: said once, for the dots stay there. In the order the engine has, nothing is.
#[test]
fn an_order_that_is_not_the_engines_is_said() {
    let behind = AtomicBool::new(false);
    let of = |hash| odd(hash, &behind).is_some();
    const LAMPS: u64 = 0x6697_dff1_5287_e544;
    for rebuild in [&[0xd997_8c76_c746_d809u64, 0x982f_3ccc_d5c0_4294][..], &[0xdb96_7f7b_25eb_a39a], &[0xe1a4_af1d_3785_a7ab]] {
        assert!(!OTHERS.iter().rev().any(|&hash| of(hash)) && !of(TRACES));
        behind.store(true, Relaxed);
        assert!(!of(LAMPS) && !rebuild.iter().any(|&hash| of(hash)), "the engine's own order");
    }
    // One of the 32 behind the last of them, before the frame's fog is put together.
    behind.store(true, Relaxed);
    assert!(OTHERS.iter().all(|&hash| of(hash)) && OTHERS.len() == 31 && !OTHERS.contains(&TRACES));
    behind.store(false, Relaxed);
    // The engine's other way, for the whole picture at once.
    assert!(of(0xb271_1644_ca55_66cc));
}

/// The way from the switches and the card to the filters, which the cases below leave out: each name is that of its own switch, and a card has both or none.
#[test]
fn the_switches_and_the_card_are_asked_for_by_their_own_names() {
    use super::super::super::card::TEST_RX_9000;
    const BOTH: &str = "LEONIDA_NATIVE_RENDER_FOG_DOTS";
    const TRACED: &str = "LEONIDA_NATIVE_RENDER_FOG_DOTS_TRACED";
    let with = |name: &str, says: &str| fog::switched(|asked| (asked == name).then(|| says.to_owned()));
    assert_eq!(with(BOTH, "0"), [[false, false], [false, false]]);
    assert_eq!(with(TRACED, "0"), [[false, false], [true, false]]);
    assert_eq!(with(TRACED, "1"), [[false, true], [true, true]]);
    if [BOTH, TRACED].iter().any(|name| std::env::var_os(name).is_some()) {
        return;
    }
    for makes in [false, true] {
        TEST_RX_9000.set(Some(makes));
        let both = [fog::lone(), on()];
        TEST_RX_9000.set(None);
        assert_eq!(both, [makes; 2], "a card that makes dots: {makes}");
    }
}

/// The program is compiled without the fast floats (`-Gis` in build.rs), for it asks whether light is a number. The compiler then marks what has to stay as it is
/// written, by a word that stands in the program (in letters of six bits, at any bit); without, it does so only where a source says `precise`, which this one
/// must not.
#[test]
fn the_program_is_compiled_exact() {
    let exact = |program: &[u8]| {
        let letters = |c: &u8| [u32::from(*c) & 31 | 32, u32::from(*c) >> 5];
        let word: Vec<bool> = b"dx.precise".iter().flat_map(letters).flat_map(|six| (0..6).map(move |i| six >> i & 1 == 1)).collect();
        let all: Vec<bool> = program.iter().flat_map(|&b| (0..8).map(move |i| b >> i & 1 == 1)).collect();
        all.windows(word.len()).any(|w| w == word)
    };
    assert!(exact(PROGRAM), "fog_dots.hlsl is not compiled with -Gis");
    assert!(!exact(include_bytes!(concat!(env!("OUT_DIR"), "/warp_field.dxil"))), "the word says nothing any more");
}

/// Who gets it: the cards that make the dots, by themselves; `0` for both filters leaves the fog as it is, and this one can be had or not without the other.
#[test]
fn a_card_that_makes_no_dots_has_no_pass() {
    // (Of both, of this one, whether the card makes them: the other filter, this one.)
    let cases = [
        (None, None, false, [false, false]),
        (None, None, true, [true, true]),
        (Some("0"), None, true, [false, false]),
        (Some("1"), None, false, [true, true]),
        (None, Some("0"), true, [true, false]),
        (None, Some("1"), false, [false, true]),
        (Some("0"), Some("1"), true, [false, true]),
        (Some("1"), Some("0"), false, [true, false]),
        (Some(" 0 "), Some("what"), true, [false, false]),
    ];
    for (both, this, makes, wanted) in cases {
        assert_eq!(super::super::fog::wanted(both, this, makes), wanted, "{both:?} {this:?} {makes}");
    }
}

/// What it costs the card, for the sizes the engine traces its fog in.
#[test]
#[ignore = "a measurement"]
fn what_taking_the_dots_out_costs() {
    let _one = super::super::held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    const RUNS: usize = 64;
    for size in [[480u32, 270u32], [640, 360], [960, 540]] {
        let all = Textures::new(&gpu.device).unwrap();
        let made = [(0x100, 16), (0x200, 10), (0x300, 24), (0x400, 41), (0x500, 10), (0x600, 24)]
            .map(|(object, format)| all.of(object, &[3, 0, 0, 0, size[0], 0, size[1], 1 | 1 << 16, format, 1, 0, 0, 5, 0]).unwrap());
        let desc = heap_of(6);
        // SAFETY: as in [`Traced::run`].
        unsafe {
            let heap: ID3D12DescriptorHeap = gpu.device.CreateDescriptorHeap(&desc).unwrap();
            let step = gpu.device.GetDescriptorHandleIncrementSize(desc.Type) as usize;
            for (i, t) in made.iter().enumerate() {
                let at = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: heap.GetCPUDescriptorHandleForHeapStart().ptr + i * step };
                if i % 3 == 0 { gpu.device.CreateShaderResourceView(&t.resource, None, at) } else { gpu.device.CreateUnorderedAccessView(&t.resource, None, None, at) }
            }
            let views = |first: u64| [0, 1, 2].map(|i| D3D12_GPU_DESCRIPTOR_HANDLE { ptr: heap.GetGPUDescriptorHandleForHeapStart().ptr + (first + i) * step as u64 });
            let timed = |runs: usize| {
                let mut took: Vec<f64> = (0..60)
                    .map(|_| {
                        let since = std::time::Instant::now();
                        gpu.run(|list| {
                            list.SetDescriptorHeaps(&[Some(heap.clone())]);
                            let kinds = |i: usize| if i % 3 == 0 { Is::Read } else { Is::Written };
                            made.iter().enumerate().for_each(|(i, t)| turn(list, &t.resource, Is::Home, kinds(i)));
                            for _ in 0..runs {
                                waits(list);
                                [0, 3].iter().zip(&PICTURES).for_each(|(&first, picture)| record(&gpu.device, list, views(first), picture, size).unwrap());
                                waits(list);
                            }
                            made.iter().enumerate().for_each(|(i, t)| turn(list, &t.resource, kinds(i), Is::Home));
                        });
                        since.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect();
                took.sort_by(f64::total_cmp);
                took[10]
            };
            println!("both pictures at {size:?}: {:.4} ms", (timed(RUNS) - timed(0)) / RUNS as f64);
        }
    }
}
