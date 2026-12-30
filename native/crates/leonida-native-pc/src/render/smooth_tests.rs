//! The filters by themselves, on the card, and the camera the one for water goes by.
use std::sync::Arc;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::passes::{Is, turn};
use super::super::testgpu::{Gpu, committed};
use super::super::textures::{Tex, Textures};
use super::water::{Camera, VIEW, Water};
use super::*;

/// One test at a time has what the filters keep.
pub(in crate::render) static ONE: Mutex<()> = Mutex::new(());

const PITCH: u32 = 1024;

fn made(all: &Textures, object: usize, [width, height]: [u32; 2], format: u32) -> Arc<Tex> {
    all.of(object, &[3, 0, 0, 0, width, 0, height, 1 | 1 << 16, format, 1, 0, 0, 5, 0]).unwrap()
}

fn fill(gpu: &Gpu, tex: &Tex, texel: impl Fn(u32, u32) -> u32) {
    let [width, height] = size(tex);
    let mut rows = vec![0u8; (PITCH * height) as usize];
    for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
        let at = (y * PITCH + 4 * x) as usize;
        rows[at..at + 4].copy_from_slice(&texel(x, y).to_le_bytes());
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [width, height], PITCH, true);
}

fn texels(gpu: &Gpu, tex: &Tex) -> Vec<Vec<u32>> {
    let [width, height] = size(tex);
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * height).into(), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&tex.resource, &buffer, DXGI_FORMAT(tex.format as i32), [width, height], PITCH, false);
    let rows = gpu.read_buffer(&buffer, 0, (PITCH * height).into());
    let word = |x: u32, y: u32| u32::from_le_bytes(rows[(y * PITCH + 4 * x) as usize..][..4].try_into().unwrap());
    (0..height).map(|y| (0..width).map(|x| word(x, y)).collect()).collect()
}

/// Red of the engine's light in 9, 9, 9 and 5 bits, and grey light in them.
pub(in crate::render) fn red(word: u32) -> f32 {
    (word & 511) as f32 * 2f32.powi((word >> 27) as i32 - 24)
}

/// The pattern of the frames alone.
const EVEN: fog::Does = fog::Does { even: true, lone: false };

fn light(v: f32) -> u32 {
    let e = v.log2().floor() as i32 + 1;
    let m = (v / 2f32.powi(e - 9)).round() as u32;
    m | m << 9 | m << 18 | ((e + 15) as u32) << 27
}

#[test]
fn a_pattern_of_four_points_in_fog_is_evened_out_and_edges_stay() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [60, 34];
    let [lit, clear, depth] = [(0x100, 42), (0x200, 24), (0x300, 41)].map(|(o, f)| made(&all, o, SIZE, f));
    assert!(fog::fits(&lit, &clear, &depth).is_ok());
    assert!(fog::fits(&lit, &depth, &clear).is_err_and(|why| why.contains("formats")));
    assert!(fog::fits(&lit, &clear, &made(&all, 0x400, [30, 17], 41)).is_err_and(|why| why.contains("[30, 17]")));
    assert_eq!([0x982f_3ccc_d5c0_4294, 0xdb96_7f7b_25eb_a39a, 0xd997_8c76_c746_d809].map(fog::after), [Some(1), Some(0), None]);

    // One point in four along rows and columns is new and four times as bright; behind x = 32 there is something near, which is black.
    let new = |x: u32, y: u32| x % 4 == 1 || y % 4 == 2;
    let near = |x: u32| x >= 32;
    fill(&gpu, &lit, |x, y| if near(x) { light(0.001) } else { light(if new(x, y) { 4.0 } else { 1.0 }) });
    // (How sure the engine is: in the last two bits.)
    fill(&gpu, &clear, |x, y| if near(x) { 0 } else { [800, 400][usize::from(new(x, y))] } | (x % 4) << 30);
    fill(&gpu, &depth, |x, _| if near(x) { 2f32 } else { 50.0 }.to_bits());
    gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, EVEN).unwrap());
    let (after, through) = (texels(&gpu, &lit), texels(&gpu, &clear));
    // The mean of four by four points, of which seven are new.
    let mean = (9.0 + 7.0 * 4.0) / 16.0;
    for (x, y) in (2..SIZE[1] - 2).flat_map(|y| (2..30).map(move |x| (x, y))) {
        let (v, c) = (red(after[y as usize][x as usize]), through[y as usize][x as usize]);
        assert!((v - mean).abs() < 0.02, "{x} {y}: {v}, not {mean}");
        assert!(((c & 1023) as f32 - (9.0 * 800.0 + 7.0 * 400.0) / 16.0).abs() < 2.0, "{x} {y}: {}", c & 1023);
        assert_eq!(c >> 30, x % 4, "{x} {y}");
    }
    // Nothing of it comes over the edge, on either side.
    for row in &after {
        assert!(red(row[31]) > 0.9 && (32..SIZE[0] as usize).all(|x| red(row[x]) < 0.0011), "{} beside {}", red(row[31]), red(row[32]));
    }
    // What is even stays as it is, to the bit.
    fill(&gpu, &lit, |_, _| light(0.75));
    fill(&gpu, &depth, |_, _| 0f32.to_bits());
    gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, EVEN).unwrap());
    assert!(texels(&gpu, &lit).iter().flatten().all(|w| *w == light(0.75)));
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// One point of each block of 8 by 4 that the engine traces comes out wrong on some cards: two by two points here, sixteen and eight apart.
#[test]
fn lone_dots_in_fog_go_and_a_beam_stays() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [96, 48];
    let [lit, clear, depth] = [(0xb00, 42), (0xc00, 24), (0xd00, 41)].map(|(o, f)| made(&all, o, SIZE, f));
    let dot = |x: u32, y: u32| (4..6).contains(&(x % 16)) && (6..8).contains(&(y % 8));
    let beam = |x: u32| (60..63).contains(&x);
    let after = |dots: bool, even: bool, lone: bool| {
        fill(&gpu, &lit, |x, y| light(if beam(x) { 3.0 } else if dots && dot(x, y) { 8.0 } else { 1.0 }));
        fill(&gpu, &clear, |x, y| if dots && dot(x, y) { 100 } else { 800 } | (x % 4) << 30);
        fill(&gpu, &depth, |x, _| if x < 30 { 5f32 } else { 50.0 }.to_bits());
        gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, fog::Does { even, lone }).unwrap());
        (texels(&gpu, &lit), texels(&gpu, &clear))
    };
    let near_the_beam = |x: u32| (52..72).contains(&x);
    for even in [false, true] {
        let (shown, _) = after(true, even, false);
        assert!(shown.iter().flat_map(|row| &row[..50]).any(|w| red(*w) > 1.5), "the dots show without it");
        let ((clean, through), (wanted, _)) = (after(true, even, true), after(false, even, false));
        for (x, y) in (3..45).flat_map(|y| (3..93).map(move |x| (x, y))) {
            let (v, of, c) = (red(clean[y][x]), red(wanted[y][x]), through[y][x]);
            // (Two of the dots' columns lie in reach of the beam, and may be as bright as that.)
            assert!((v - of).abs() < 0.02 || near_the_beam(x as u32) && v < 3.01, "{x} {y}: {v}, not {of}");
            assert_eq!((c & 1023, c >> 30), (800, x as u32 % 4), "{x} {y}");
        }
        assert!((20..28).all(|y| red(clean[y][61]) > 0.95 * red(wanted[y][61])), "the beam is as bright as before");
    }
    // Fog without such dots, and nothing evened out: to the bit as it was.
    let (same, _) = after(false, false, true);
    assert!(same.iter().all(|row| row.iter().zip(0..).all(|(w, x)| *w == light(if beam(x) { 3.0 } else { 1.0 }))));
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A point of fog: its light, how much is seen through it (of 1023), and how far away it is what stands there.
type Fogged = ([f32; 3], u32, f32);
/// A wall, and thick fog behind it.
const WALL: Fogged = ([0.05, 0.05, 0.06], 1000, 5.0);
const FOG: Fogged = ([0.8, 0.9, 1.0], 500, 80.0);

/// As [`light`], in colour.
fn coloured(c: [f32; 3]) -> u32 {
    let e = c.iter().fold(2f32.powi(-15), |a, b| a.max(*b)).log2().floor() as i32 + 1;
    let [r, g, b] = c.map(|v| (v / 2f32.powi(e - 9)).round() as u32);
    r | g << 9 | b << 18 | ((e + 15) as u32) << 27
}

/// Lone dots alone are taken out of these: the light and the clearness before and after it.
fn without_lone_dots(gpu: &Gpu, all: &Textures, of: &dyn Fn(u32, u32) -> Fogged) -> [[Vec<Vec<u32>>; 2]; 2] {
    let [lit, clear, depth] = [(0xb00, 42), (0xc00, 24), (0xd00, 41)].map(|(o, f)| made(all, o, [96, 48], f));
    fill(gpu, &lit, |x, y| coloured(of(x, y).0));
    // (Three times the same number, and how sure the engine is.)
    fill(gpu, &clear, |x, y| (of(x, y).1 * 0x10_0401) | (x % 4) << 30);
    fill(gpu, &depth, |x, y| of(x, y).2.to_bits());
    let before = [&lit, &clear].map(|t| texels(gpu, t));
    gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, fog::Does { even: false, lone: true }).unwrap());
    [before, [&lit, &clear].map(|t| texels(gpu, t))]
}

/// The third and the third in the fifth row of each eight by eight points, as large as they are traced and twice as large, each kind of wrong.
fn dotted(cell: u32, kind: usize, of: impl Fn(u32, u32) -> Fogged) -> impl Fn(u32, u32) -> Fogged {
    move |x, y| {
        let (c, through, far) = of(x, y);
        match kind {
            _ if x / cell % 8 != 2 || !(y / cell).is_multiple_of(4) => (c, through, far),
            0 => ([c[0] * 3.0, c[1] * 4.0, c[2] * 9.0], through, far),
            1 => ([0.0, 0.0, c[2]], through, far),
            2 => (c, 100, far),
            _ => (c, 1023, far),
        }
    }
}

/// Too bright and blue, without red and green, or wrong only in how much is seen through them: to the bit what is there without them, up to the
/// picture's edges.
#[test]
fn every_kind_of_lone_dot_in_fog_goes() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    for (cell, kind) in [1, 2].into_iter().flat_map(|cell| (0..4).map(move |kind| (cell, kind))) {
        let [as_it_is, _] = without_lone_dots(&gpu, &all, &|_, _| FOG);
        let [dots, after] = without_lone_dots(&gpu, &all, &dotted(cell, kind, |_, _| FOG));
        assert!(dots != as_it_is && after == as_it_is, "{cell} points wide, kind {kind}");
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Beside the edge of a wall that stands before the fog, on either side of it, a dot gets what is around it on its own side: on the wall not the light of
/// the fog behind.
#[test]
fn lone_dots_beside_an_edge_get_what_is_on_their_side() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    // (Dots lie at 36 and 37.)
    for (edge, kind) in [35, 36, 38, 39].into_iter().flat_map(|edge| (0..4).map(move |kind| (edge, kind))) {
        let wall = |x: u32, _: u32| if x < edge { WALL } else { FOG };
        let [as_it_is, _] = without_lone_dots(&gpu, &all, &wall);
        let [dots, after] = without_lone_dots(&gpu, &all, &dotted(2, kind, wall));
        assert!(dots != as_it_is && after == as_it_is, "an edge at {edge}, kind {kind}");
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// What is so small that nothing as far away lies three points beside it is no dot: it does not get the fog behind it.
#[test]
fn something_small_before_thick_fog_stays_as_it_is() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let is: [(&str, fn(u32, u32) -> bool); 4] = [
        ("one point", |x, y| x == 40 && y == 20),
        ("three by three", |x, y| (40..43).contains(&x) && (20..23).contains(&y)),
        ("a wire that goes up one point in two", |x, y| y == x / 2),
        ("a pole", |x, _| x == 40),
    ];
    for (what, there) in is {
        let [before, after] = without_lone_dots(&gpu, &all, &|x, y| if there(x, y) { WALL } else { FOG });
        assert!(before == after, "{what}");
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A dot on something so small that nothing as far away lies three points beside it: its light goes down to the brightest around it, and what is seen
/// through it stays. (A dot there that is no brighter than that, or wrong in the clearness alone, is not known from the thing itself: it stays.)
#[test]
fn a_dot_on_something_small_is_no_brighter_than_all_around_it() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    // (Three by three points, and two by two of them the dot.)
    let leaf = |x: u32, y: u32| (35..38).contains(&x) && (8..11).contains(&y);
    let dot = |x: u32, y: u32| (36..38).contains(&x) && (8..10).contains(&y);
    let of = |light: [f32; 3], through: u32| move |x: u32, y: u32| if dot(x, y) { (light, through, 5.0) } else if leaf(x, y) { WALL } else { FOG };
    let [bright, after] = without_lone_dots(&gpu, &all, &of([1.5, 2.0, 5.4], 700));
    let [held_down, _] = without_lone_dots(&gpu, &all, &of(FOG.0, 700));
    assert!(bright != held_down && after == held_down);
    // Too bright in blue alone: the other two stay what they are. (A sixteenth: the three have one exponent, and this one is exact beside either blue.)
    let [_, after] = without_lone_dots(&gpu, &all, &of([0.0625, 0.0625, 5.4], 1000));
    let [held_down, _] = without_lone_dots(&gpu, &all, &of([0.0625, 0.0625, FOG.0[2]], 1000));
    assert!(after == held_down);
    for (light, through) in [([0.0, 0.0, 0.06], 1000), (WALL.0, 100), (WALL.0, 1023)] {
        let [before, after] = without_lone_dots(&gpu, &all, &of(light, through));
        assert!(before == after, "{light:?} {through}");
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A distance that is no number is like none, not like the sky either: such a point is not held to the sky around it, and a dot in the sky not to it.
#[test]
fn a_distance_that_is_no_number_is_like_no_other() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let sky: Fogged = (FOG.0, FOG.1, 2e4);
    for odd in [f32::NAN, -f32::NAN, f32::from_bits(0x7f80_0001)] {
        // One that is darker and clearer than the sky.
        let [before, after] = without_lone_dots(&gpu, &all, &|x, y| if (x, y) == (40, 20) { (WALL.0, WALL.1, odd) } else { sky });
        assert!(before == after, "{:#x}: held to the sky", odd.to_bits());
        // A dot in the sky three points beside one as bright.
        let two = |second: Fogged| move |x: u32, y: u32| if (x, y) == (40, 20) { ([4.0, 6.0, 8.0], 100, odd) } else if (x, y) == (43, 20) { second } else { sky };
        let [_, after] = without_lone_dots(&gpu, &all, &two(([4.0, 6.0, 8.0], 100, 2e4)));
        let [clean, _] = without_lone_dots(&gpu, &all, &two(sky));
        assert!((after[0][20][43], after[1][20][43]) == (clean[0][20][43], clean[1][20][43]), "{:#x}: a dot is held to it", odd.to_bits());
    }
    // The sky is like itself, also where it is endlessly far away.
    for far in [2e4, f32::INFINITY] {
        let [clean, _] = without_lone_dots(&gpu, &all, &|_, _| (FOG.0, FOG.1, far));
        let [_, after] = without_lone_dots(&gpu, &all, &dotted(2, 1, |_, _| (FOG.0, FOG.1, far)));
        assert!(after == clean, "{far}");
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Nor is it for the pattern of the frames: beside the sky such a point keeps its light, and the sky does not get any of it.
#[test]
fn a_distance_that_is_no_number_is_not_evened_out_with_the_sky() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let [lit, clear, depth] = [(0xb00, 42), (0xc00, 24), (0xd00, 41)].map(|(o, f)| made(&all, o, [96, 48], f));
    for (odd, stays) in [(f32::NAN, true), (f32::from_bits(0x7f80_0001), true), (3e4, false)] {
        let here = |x: u32, y: u32| (x, y) == (40, 20);
        fill(&gpu, &lit, |x, y| light(if here(x, y) { 4.0 } else { 1.0 }));
        fill(&gpu, &clear, |x, y| if here(x, y) { 100 } else { 800 });
        fill(&gpu, &depth, |x, y| if here(x, y) { odd } else { 2e4 }.to_bits());
        let before = [&lit, &clear].map(|t| texels(&gpu, t));
        gpu.run(|list| fog::record(&gpu.device, list, &lit, &clear, &depth, EVEN).unwrap());
        assert_eq!(before == [&lit, &clear].map(|t| texels(&gpu, t)), stays, "{:#x}", odd.to_bits());
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

// ---- Double glass --------------------------------------------------------------------------------------------------------------------------

/// Size of a layer of glass here.
const GLASS: [u32; 2] = [60, 34];

/// What such a layer is described with, as [`made`] does.
pub(in crate::render) const LAYER_OF_GLASS: [u32; 14] = [3, 0, 0, 0, GLASS[0], 0, GLASS[1], 1 | 1 << 16, 17, 1, 0, 0, 5, 0];

/// Draws glass into its layer: which way it faces, and its depth.
pub(in crate::render) fn draw_glass(gpu: &Gpu, layer: &Tex, of: &dyn Fn(u32, u32) -> (u32, f32)) {
    let rows: Vec<u8> = (0..GLASS[1])
        .flat_map(|y| {
            let mut row: Vec<u8> = (0..GLASS[0]).map(|x| of(x, y)).flat_map(|(way, depth)| [way.to_le_bytes(), depth.to_le_bytes()].concat()).collect();
            row.resize(PITCH as usize, 0);
            row
        })
        .collect();
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&from, 0, &rows);
    gpu.copy_rows(&layer.resource, &from, DXGI_FORMAT(layer.format as i32), GLASS, PITCH, true);
}

/// What is in such a layer, row by row.
pub(in crate::render) fn glass_drawn(gpu: &Gpu, layer: &Tex) -> Vec<(u32, f32)> {
    let len = u64::from(PITCH * GLASS[1]);
    let back = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&layer.resource, &back, DXGI_FORMAT(layer.format as i32), GLASS, PITCH, false);
    let bytes = gpu.read_buffer(&back, 0, len);
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let texel = |x: u32, y: u32| (y * PITCH + 8 * x) as usize;
    (0..GLASS[1]).flat_map(|y| (0..GLASS[0]).map(move |x| texel(x, y))).map(|at| (word(at), f32::from_bits(word(at + 4)))).collect()
}

/// Two panes half a degree apart, as a chessboard, with a mark above the direction.
pub(in crate::render) fn two_panes(x: u32, y: u32) -> (u32, f32) {
    let turned = |by: f32| direction([by.sin(), 0.3, -by.cos()]) | 0x4000_0000;
    if (x + y) % 2 == 0 { (turned(0.4), 0.01098) } else { (turned(0.409), 0.01097) }
}

/// No glass was ever seen.
pub(in crate::render) fn no_glass_yet() {
    panes::forget();
}

/// The layer of glass after two frames of a piece of it (the first only finds what there is), and whether there was double glass.
fn after_two_frames(gpu: &Gpu, all: &Textures, of: &dyn Fn(u32, u32) -> (u32, f32)) -> (Vec<(u32, f32)>, bool) {
    let layer = all.of(0x100, &LAYER_OF_GLASS).unwrap();
    assert!(panes::fits(&layer).is_ok() && panes::fits(&made(all, 0x200, GLASS, 41)).is_err());
    no_glass_yet();
    let mut found = [true; 2];
    for found in &mut found {
        draw_glass(gpu, &layer, of);
        gpu.run(|list| *found = panes::record(&gpu.device, list, &layer).unwrap());
    }
    assert!(!found[0], "nothing is known in the first frame");
    (glass_drawn(gpu, &layer), found[1])
}

#[test]
fn two_panes_of_double_glass_get_one_direction_and_other_glass_keeps_its_own() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    // Half a degree apart, with a mark above the direction.
    let turned = |by: f32| direction([by.sin(), 0.3, -by.cos()]) | 0x4000_0000;
    let [front, behind] = [turned(0.4), turned(0.409)];
    let chess = |x: u32, y: u32| (x + y) % 2 == 0;
    let quarter = |x: u32, y: u32| x % 2 == 0 && y % 2 == 1;
    let inside = |x: u32, y: u32| (4..56).contains(&x) && (4..30).contains(&y);
    let ways: [&dyn Fn(u32, u32) -> bool; 3] = [&chess, &quarter, &|x, y| !quarter(x, y)];
    for (n, is_front) in ways.into_iter().enumerate() {
        let of = |x: u32, y: u32| match (inside(x, y), is_front(x, y)) {
            (false, _) => (0, 0.0),
            (_, true) => (front, 0.01098),
            _ => (behind | 0x0300_0000, 0.01097),
        };
        let (after, found) = after_two_frames(&gpu, &all, &of);
        assert!(found, "way {n}");
        let mut seen = std::collections::BTreeSet::new();
        for (i, &(way, depth)) in after.iter().enumerate() {
            let (x, y) = (i as u32 % 60, i as u32 / 60);
            let was = of(x, y);
            assert_eq!((way >> 24, depth), (was.0 >> 24, was.1), "marks and depth stay: way {n}, {x} {y}");
            // (At the edge a point may have nothing to both sides.)
            if (5..55).contains(&x) && (5..29).contains(&y) {
                seen.insert(way & 0xff_ffff);
            }
        }
        assert!(seen.len() == 1 && [front, behind].iter().any(|w| seen.contains(&(w & 0xff_ffff))), "way {n}: {seen:x?}");
    }
    let others: [(&str, &dyn Fn(u32, u32) -> (u32, f32)); 4] = [
        ("one pane", &|_, _| (front, 0.01)),
        ("a bent pane", &|x, y| (0x40_0000 + ((0x700 + 4 * y) << 12) + 0x600 + 6 * x, 0.01)),
        ("panes far behind each other", &|x, y| if chess(x, y) { (front, 0.01) } else { (behind, 0.008) }),
        ("panes that face different ways", &|x, y| if chess(x, y) { (front, 0.01) } else { (turned(0.9), 0.01) }),
    ];
    for (what, of) in others {
        let (after, found) = after_two_frames(&gpu, &all, of);
        assert!(!found && after.iter().enumerate().all(|(i, &is)| is == of(i as u32 % 60, i as u32 / 60)), "{what}");
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

// ---- Water --------------------------------------------------------------------------------------------------------------------------------

type Axis = [f32; 3];
const HALF: [f32; 2] = [0.8, 0.4];
const NEAR: f32 = 0.1;

/// The axes of a camera that looks down by `down` and to the side by `aside`: across, up, ahead.
pub(in crate::render) fn axes(down: f32, aside: f32) -> [Axis; 3] {
    let ((s, c), (t, d)) = (down.sin_cos(), aside.sin_cos());
    [[d, -t, 0.0], [s * t, s * d, c], [c * t, c * d, -s]]
}

fn dot(a: Axis, b: Axis) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The engine's constants for a camera, with where the one before was. That picture was moved by a part of a point.
pub(in crate::render) fn constants(axes: [Axis; 3], at: Axis, before: ([Axis; 3], Axis)) -> [u8; VIEW] {
    let mut w = [0f32; VIEW / 4];
    for k in 0..3 {
        (w[4 * k], w[4 * k + 1], w[4 * k + 2], w[48 + k]) = (axes[0][k], axes[1][k], -axes[2][k], -at[k]);
    }
    (w[15], w[16], w[21], w[27], w[30], w[51]) = (1.0, 1.0 / HALF[0], 1.0 / HALF[1], -1.0, NEAR, 1.0);
    let ([across, up, ahead], from) = before;
    let moved = [0, 1, 2].map(|k| at[k] - from[k]);
    for k in 0..3 {
        (w[104 + 4 * k], w[105 + 4 * k], w[107 + 4 * k]) = (across[k] / HALF[0] + 0.003 * ahead[k], up[k] / HALF[1] - 0.002 * ahead[k], ahead[k]);
    }
    let depth = dot(moved, ahead);
    (w[116], w[117], w[118], w[119]) = (dot(moved, across) / HALF[0] + 0.003 * depth, dot(moved, up) / HALF[1] - 0.002 * depth, NEAR, depth);
    let mut bytes = [0; VIEW];
    bytes.chunks_exact_mut(4).zip(w).for_each(|(b, w)| b.copy_from_slice(&w.to_le_bytes()));
    bytes
}

#[test]
fn a_place_on_the_water_is_found_in_the_picture_before() {
    let (now, at) = (axes(0.6, 0.05), [10.0, -4.0, 3.0]);
    let (then, from) = (axes(0.58, 0.02), [10.2, -4.3, 3.1]);
    let last = Camera::of(&constants(then, from, (then, from))).unwrap();
    // By the engine's own word, and by what the two cameras say themselves where it speaks of another picture.
    for before in [(then, from), (axes(0.1, 1.0), [0.0; 3])] {
        let camera = Camera::of(&constants(now, at, before)).unwrap();
        let (w, restarted) = camera.words(Some(&last));
        assert!(!restarted);
        assert_eq!(w[..4], [HALF[0], HALF[1], -0.0, NEAR]);
        for (x, y, far) in [(0.0, 0.0, 5.0), (0.7, -0.4, 12.0), (-0.9, 0.8, 80.0)] {
            // Where that is in the world, and where the camera before saw it.
            let place: Axis = std::array::from_fn(|k| at[k] + far * (now[2][k] + x * HALF[0] * now[0][k] + y * HALF[1] * now[1][k]) - from[k]);
            let want = [dot(place, then[0]) / HALF[0], dot(place, then[1]) / HALF[1]].map(|v| v / dot(place, then[2]));
            let there = [x * HALF[0] * far, y * HALF[1] * far, far, 1.0];
            let row = |r: usize| (0..4).map(|k| w[4 * r + k] * there[k]).sum::<f32>();
            let is = [row(1), row(2)].map(|v| v / row(3));
            assert!((0..2).all(|i| (is[i] - want[i]).abs() < 2e-3), "{is:?}, not {want:?}");
        }
        // What is a point's place: along these from the camera, times how far away it is.
        assert!((0..3).all(|k| (w[16 + k] - now[0][k] * HALF[0]).abs() < 1e-6 && (w[20 + k] - now[1][k] * HALF[1]).abs() < 1e-6 && w[24 + k] == now[2][k]));
        assert!(camera.words(None).1);
    }
    // Another scene: nothing of the picture before is of use.
    for (axes, at) in [(axes(0.6, 1.0), at), (now, [40.0, -4.0, 3.0])] {
        assert!(Camera::of(&constants(axes, at, (axes, at))).unwrap().words(Some(&last)).1);
    }
    assert_eq!(Camera::of(&[0; VIEW]), None);
    let mut bent = constants(now, at, (then, from));
    bent[..4].copy_from_slice(&3f32.to_le_bytes());
    assert_eq!(Camera::of(&bent), None);
}

/// The engine's word for a direction, in two numbers of 12 bits.
pub(in crate::render) fn direction(d: Axis) -> u32 {
    let sum = d.iter().map(|v| v.abs()).sum::<f32>();
    let [x, y] = [d[0], d[1]].map(|v| ((v / sum + 1.0) * 0.5 * 4095.0).round() as u32);
    x | y << 12
}

#[test]
fn water_gathers_its_rays_and_its_own_frames() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const SIZE: [u32; 2] = [64, 48];
    const RAYS: [u32; 2] = [32, 24];
    let [rays, distances, given] = [(0x100, 42), (0x200, 34), (0x300, 26)].map(|(o, f)| made(&all, o, RAYS, f));
    let [surfaces, before, depth, lit] = [(0x400, 28), (0x500, 28), (0x600, 41), (0x700, 42)].map(|(o, f)| made(&all, o, SIZE, f));
    let exposure = made(&all, 0x800, [1, 1], 41);
    let (sight, at) = (axes(0.6, 0.0), [0.0, 0.0, 2.0]);
    let camera = Camera::of(&constants(sight, at, (sight, at))).unwrap();
    // Flat water at a height of nought, but for the first columns, where there is none.
    let ahead = |x: f32, y: f32| -> Axis { std::array::from_fn(|k| sight[2][k] + x * HALF[0] * sight[0][k] + y * HALF[1] * sight[1][k]) };
    let across = |x: u32, y: u32| [(x as f32 + 0.5) / SIZE[0] as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / SIZE[1] as f32 * 2.0];
    let water = |x: u32| x >= 8;
    let faces = |x: u32, _: u32| if water(x) { 0x1080_0800 } else { 0 };
    fill(&gpu, &surfaces, faces);
    fill(&gpu, &before, faces);
    fill(&gpu, &depth, |x, y| {
        let [a, b] = across(x, y);
        (NEAR * -ahead(a, b)[2] / at[2]).to_bits()
    });
    // (Every ray goes from the second point of its four, a few are none.)
    let none = |x: u32, y: u32| (x + 3 * y) % 11 == 0;
    fill(&gpu, &rays, |x, y| {
        let [a, b] = across(2 * x + 1, 2 * y);
        let [i, j, k] = ahead(a, b);
        if none(x, y) { u32::MAX } else { direction([i, j, -k]) | 1 << 24 }
    });
    fill(&gpu, &distances, |_, _| 0x4900);
    fill(&gpu, &exposure, |_, _| 1f32.to_bits());
    let scales = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&scales, 0, &[2f32.to_le_bytes(), 1f32.to_le_bytes()].concat());
    // SAFETY: a plain question.
    let place = unsafe { scales.GetGPUVirtualAddress() };
    let w = |frame: u64, place: u64| Water {
        rays: &rays,
        distances: &distances,
        light: &given,
        surfaces: &surfaces,
        surfaces_before: &before,
        depth: &depth,
        exposure: &exposure,
        lit: &lit,
        camera,
        weight: 0.1,
        scales: place,
        numbers: [2.0, 1.0],
        frame,
    };
    assert!(w(0, 0).fits().is_ok());
    assert!(Water { rays: &surfaces, ..w(0, 0) }.fits().is_err_and(|why| why.contains("the engine writes [64, 48]")));
    assert!(Water { distances: &given, ..w(0, 0) }.fits().is_err_and(|why| why.contains("formats")));
    assert!(water::after(0x9a33_a94e_2820_9a2f) && !water::after(0x441c_0b39_40dd_fa2d));

    // Grey light of a power of two, as rays have it.
    let grey = |power: u32| (15 + power) << 6 | (15 + power) << 17 | (15 + power) << 27;
    let run = |frame: u64, place: u64| {
        fill(&gpu, &lit, |_, _| 7);
        gpu.run(|list| water::record(&gpu.device, list, &w(frame, place)).unwrap());
        texels(&gpu, &lit)
    };
    // As bright everywhere: it stays so, twice as large by the engine's scales; what is no water is left alone.
    for from in [place, 0] {
        water::forget();
        fill(&gpu, &given, |_, _| grey(1));
        for frame in 0..3 {
            for row in run(frame, from) {
                assert!(row[..8].iter().all(|w| *w == 7) && row[8..].iter().all(|w| (red(*w) - 4.0).abs() < 0.03), "{:?}", row.iter().map(|w| red(*w)).collect::<Vec<_>>());
            }
        }
    }
    // Every ray another light in every frame: how far points are from their mean, as a part of it.
    let hash = |x: u32, y: u32, frame: u64| ((x * 73 + y * 179 + frame as u32 * 283) ^ 0x5bd1).wrapping_mul(0x9e37_79b1) >> 30;
    let grain = |rows: &[Vec<u32>]| {
        let all: Vec<f32> = rows.iter().flat_map(|r| &r[8..]).map(|w| red(*w)).collect();
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        ((all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt() / mean, mean)
    };
    water::forget();
    let mut each = vec![];
    for frame in 0..10 {
        fill(&gpu, &given, |x, y| grey(hash(x, y, frame)));
        each.push(grain(&run(frame, place)));
    }
    let raw: Vec<f32> = (0..RAYS[1]).flat_map(|y| (4..RAYS[0]).map(move |x| 2f32.powi(hash(x, y, 0) as i32))).collect();
    let mean = raw.iter().sum::<f32>() / raw.len() as f32;
    let raw = (raw.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / raw.len() as f32).sqrt() / mean;
    println!("grain: {raw:.3} of the rays, then {:?}", each.iter().map(|g| (g.0 * 1000.0).round() / 1000.0).collect::<Vec<_>>());
    assert!(each[0].0 < 0.75 * raw, "{} of {raw}", each[0].0);
    assert!(each[9].0 < 0.75 * each[0].0, "{each:?}");
    // It is no darker for that than what holds bright rays down makes of it.
    assert!(each[9].1 > 0.7 * 2.0 * mean && each[9].1 < 1.05 * 2.0 * mean, "{} of {}", each[9].1, 2.0 * mean);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// What each costs the card for a picture of 2560x1440 (fog is a quarter of that, as the engine has it).
#[test]
#[ignore = "a measurement"]
fn what_the_filters_cost() {
    let _one = held(&ONE);
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    const RUNS: usize = 16;
    let timed = |f: &dyn Fn(&ID3D12GraphicsCommandList7)| {
        let mut took: Vec<f64> = (0..120)
            .map(|_| {
                let since = std::time::Instant::now();
                gpu.run(|list| (0..RUNS).for_each(|_| f(list)));
                since.elapsed().as_secs_f64() * 1000.0 / RUNS as f64
            })
            .collect();
        took.sort_by(f64::total_cmp);
        took[20]
    };
    const FOG: [u32; 2] = [960, 540];
    let [lit, clear, depth] = [(0x100, 42), (0x200, 24), (0x300, 41)].map(|(o, f)| made(&all, o, FOG, f));
    // (As large as it is drawn at 2560x1440: without glass, then a chessboard of two panes all over.)
    let layer = made(&all, 0xc00, [2560, 1440], 17);
    let rows = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 20480 * 1440, D3D12_RESOURCE_FLAG_NONE);
    let ways = [0.4f32, 0.409].map(|by| direction([by.sin(), 0.3, -by.cos()]));
    for (what, glass) in [("none", false), ("all over", true)] {
        let bytes: Vec<u8> = (0..1440u32).flat_map(|y| (0..2560u32).map(move |x| (x + y) % 2)).flat_map(|n| if glass { u64::from(ways[n as usize]) | u64::from(0.01f32.to_bits()) << 32 } else { 0 }.to_le_bytes()).collect();
        gpu.write_buffer(&rows, 0, &bytes);
        gpu.copy_rows(&layer.resource, &rows, DXGI_FORMAT(layer.format as i32), [2560, 1440], 20480, true);
        panes::forget();
        println!("double glass, {what}: {:.3} ms", timed(&|list| drop(panes::record(&gpu.device, list, &layer).unwrap())));
    }
    println!("fog: {:.3} ms", timed(&|list| fog::record(&gpu.device, list, &lit, &clear, &depth, EVEN).unwrap()));

    const SIZE: [u32; 2] = [2560, 1440];
    let [rays, distances, given] = [(0x400, 42), (0x500, 34), (0x600, 26)].map(|(o, f)| made(&all, o, SIZE.map(|s| s / 2), f));
    let [surfaces, before, depth, lit] = [(0x700, 28), (0x800, 28), (0x900, 41), (0xa00, 42)].map(|(o, f)| made(&all, o, SIZE, f));
    let exposure = made(&all, 0xb00, [1, 1], 41);
    let (sight, at) = (axes(0.6, 0.0), [0.0, 0.0, 2.0]);
    let camera = Camera::of(&constants(sight, at, (sight, at))).unwrap();
    for (what, value) in [("no water in it", 0f32), ("all of it water", 0.5)] {
        let clear = |tex: &Tex, v: f32| {
            let desc = D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0 };
            let there = D3D12_DESCRIPTOR_HEAP_DESC { Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE, ..desc };
            // SAFETY: a view of a texture of this test's, in heaps that live until the list has run.
            unsafe {
                let [seen, kept]: [ID3D12DescriptorHeap; 2] = [&desc, &there].map(|d| gpu.device.CreateDescriptorHeap(d).unwrap());
                for h in [&seen, &kept] {
                    gpu.device.CreateUnorderedAccessView(&tex.resource, None, None, h.GetCPUDescriptorHandleForHeapStart());
                }
                gpu.run(|list| {
                    list.SetDescriptorHeaps(&[Some(seen.clone())]);
                    turn(list, &tex.resource, Is::Home, Is::Written);
                    list.ClearUnorderedAccessViewFloat(seen.GetGPUDescriptorHandleForHeapStart(), kept.GetCPUDescriptorHandleForHeapStart(), &tex.resource, &[v; 4], &[]);
                    turn(list, &tex.resource, Is::Written, Is::Home);
                });
            }
        };
        clear(&surfaces, value);
        clear(&before, value);
        clear(&depth, 0.01);
        clear(&given, 1.0);
        clear(&exposure, 1.0);
        water::forget();
        let frame = std::cell::Cell::new(0);
        let took = timed(&|list| {
            frame.set(frame.get() + 1);
            let w = Water {
                rays: &rays,
                distances: &distances,
                light: &given,
                surfaces: &surfaces,
                surfaces_before: &before,
                depth: &depth,
                exposure: &exposure,
                lit: &lit,
                camera,
                weight: 0.1,
                scales: 0,
                numbers: [1.0, 1.0],
                frame: frame.get(),
            };
            water::record(&gpu.device, list, &w).unwrap();
        });
        println!("water, {what}: {took:.3} ms");
    }
}
