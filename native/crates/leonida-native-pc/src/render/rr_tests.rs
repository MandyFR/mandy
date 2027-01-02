//! The camera's constants, which of what was told fits a picture, and the program that makes the guides, on the card.
use super::super::testgpu::{Gpu, committed};
use super::super::textures::Textures;
use super::*;

const PITCH: u32 = 256;
const SIZE: [u32; 2] = [32, 16];
/// One test at a time has the lists of things that move.
static ONE: Mutex<()> = Mutex::new(());

/// A camera's constants: turned about the vertical axis, moved by parts of a pixel.
fn constants(angle: f32, jitter: [f32; 2], near: f32) -> [u8; VIEW] {
    let (s, c) = angle.sin_cos();
    let mut words = [0f32; VIEW / 4];
    let turned = [[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for (r, row) in turned.iter().enumerate() {
        for (k, v) in row.iter().enumerate() {
            words[4 * r + k] = *v;
            words[32 + 4 * k + r] = *v;
        }
    }
    (words[16], words[21]) = (1.5, 2.5);
    (words[24], words[25], words[27], words[30]) = (jitter[0], jitter[1], -1.0, near);
    words[48..51].copy_from_slice(&[-10.0, -20.0, -30.0]);
    let mut bytes = [0; VIEW];
    bytes.chunks_exact_mut(4).zip(words).for_each(|(b, w)| b.copy_from_slice(&w.to_le_bytes()));
    bytes
}

#[test]
fn a_camera_is_known_by_its_constants() {
    let view = View::of(&constants(0.5, [0.01, -0.02], 0.1)).unwrap();
    assert_eq!((view.eye, view.jitter), ([10.0, 20.0, 30.0], [0.01, -0.02]));
    assert_eq!((view.projection[2], view.projection[3]), ([0.0, 0.0, 0.0, -1.0], [0.0, 0.0, 0.1, 0.0]));
    // Where it is comes out as nought.
    let m = view.of_world();
    let at: Vec<f32> = (0..3).map(|c| (0..3).map(|r| view.eye[r] * m[r][c]).sum::<f32>() + m[3][c]).collect();
    assert!(at.iter().all(|v| v.abs() < 1e-4), "{at:?}");
    // Its moves, in pixels: x the other way round.
    assert!(view.moved([-0.01 * 0.5 * 200.0, -0.02 * 0.5 * 100.0], [200, 100]) && !view.moved([1.0, 1.0], [200, 100]));
    for broken in [0, 16, 27, 32] {
        let mut bytes = constants(0.5, [0.0; 2], 0.1);
        bytes[4 * broken..4 * broken + 4].copy_from_slice(&7f32.to_le_bytes());
        assert_eq!(View::of(&bytes).is_none(), broken != 16, "word {broken}");
    }
    assert_eq!(View::of(&[0; VIEW]), None);
}

#[test]
fn it_says_what_it_does_and_why_it_does_nothing() {
    let good = || Known { asked: true, given_up: false, dlss: true, there: Ok(()), rays: true, filters: OFF, last: Some(Ok(())) };
    let not = |why: &str| Some(Err(why.to_owned()));
    let gone = "the engine's camera is not found";
    let refused = [Some(0), Some(0), Some(0xbad0_0004)];
    // (The library may have it without a file in our folders: then nothing is said of the file. To have it is not to run.)
    let has = [Some(1), Some(0), Some(1)];
    assert_eq!([answer(has, false), answer(has, true)], [Ok(()), Ok(())]);
    for (known, want) in [
        (Known { asked: false, ..good() }, "Ray Reconstruction is off"),
        (good(), "Ray Reconstruction: makes the pictures now"),
        (Known { last: None, ..good() }, "Ray Reconstruction: on, waits for the next picture"),
        (Known { there: answer(has, false), last: None, ..good() }, "Ray Reconstruction: on, waits for the next picture"),
        // (Switched on during play; and where the engine's code was not what was expected.)
        (Known { filters: 0, ..good() }, "Ray Reconstruction: on, complete from the next start: until then the game's own filters run too"),
        (Known { filters: STAY, ..good() }, "Ray Reconstruction: on, but the game's own filters could not be turned off"),
        (Known { dlss: false, ..good() }, "No Ray Reconstruction: DLSS is not the upscaler"),
        (Known { there: answer(refused, false), last: None, ..good() }, "No Ray Reconstruction: nvngx_dlssd.dll is missing: `mandy get-dlss` fetches it"),
        (Known { there: answer([Some(0), Some(1), None], false), last: None, ..good() }, "No Ray Reconstruction: it needs a newer driver"),
        (Known { there: answer(refused, true), last: None, ..good() }, "No Ray Reconstruction: another driver wanted: Some(0), the library's answer: Some(bad00004)"),
        (Known { last: not(gone), ..good() }, "No Ray Reconstruction: the engine's camera is not found"),
        (Known { rays: false, last: not(gone), ..good() }, "No Ray Reconstruction: ray tracing is off"),
        (Known { given_up: true, last: not("the library refuses a picture (0x1)"), ..good() }, "No Ray Reconstruction: given up until the next start: the library refuses a picture (0x1)"),
        // (It was switched off and on again since.)
        (Known { given_up: true, last: None, ..good() }, "No Ray Reconstruction: given up until the next start"),
    ] {
        assert_eq!(said(&State::of(known)), want);
    }
}

/// Textures as the engine has them; `flags`: a target, depth, written by shaders.
fn made(all: &Textures, object: usize, [width, height]: [u32; 2], format: u32, flags: u32) -> Arc<Tex> {
    all.of(object, &[3, 0, 0, 0, width, 0, height, 1 | 1 << 16, format, 1, 0, 0, flags, 0]).unwrap()
}

fn fill(gpu: &Gpu, tex: &Tex, format: DXGI_FORMAT, bytes: usize, texel: impl Fn(u32, u32) -> u32) {
    let mut rows = vec![0u8; (PITCH * SIZE[1]) as usize];
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let at = (y * PITCH) as usize + x as usize * bytes;
            rows[at..at + bytes].copy_from_slice(&texel(x, y).to_le_bytes()[..bytes]);
        }
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&tex.resource, &buffer, format, SIZE, PITCH, true);
}

fn half(h: u16) -> f32 {
    let (e, m) = (i32::from(h >> 10 & 31), f32::from(h & 0x3ff));
    let v = if e == 0 { m * 2f32.powi(-24) } else { (1024.0 + m) * 2f32.powi(e - 25) };
    if h >> 15 != 0 { -v } else { v }
}

/// What the engine let go goes a few frames later, whoever was told of it: no list is begun with it any more, however lately it was told.
#[test]
fn what_the_engine_let_go_is_in_no_picture() {
    let gpu = Gpu::software();
    let all = Textures::new(&gpu.device).unwrap();
    let [colour, facing, head_on] = [0x100usize, 0x200, 0x300].map(|o| Arc::downgrade(&made(&all, o, SIZE, 28, 5)));
    let (depth, vectors) = (made(&all, 0x400, SIZE, 20, 2), made(&all, 0x500, SIZE, 34, 5));
    let mut told = Told::default();
    told.surfaces.push_back(Surfaces { frame: 100, depth: depth.id, size: SIZE, textures: [colour, facing.clone(), head_on] });
    let wanted = Wanted { render: SIZE, jitter: [0.0; 2], depth: &depth, vectors: &vectors, hdr: true, vectors_at_output: false };
    let why = |told: &Told| look(told, &wanted, 101, false).err().unwrap_or_default();
    assert!(why(&told).contains("camera"), "the surfaces are found");

    // (Another size at the same object: the one before is let go, and is there for the lists that have it.)
    made(&all, 0x200, [64, 64], 28, 5);
    assert!(facing.upgrade().is_some());
    assert!(why(&told).contains("surfaces are gone"));
}

/// The same of what water and glass were told: a picture goes without them, and has them again once they are told anew.
#[test]
fn water_and_glass_the_engine_let_go_are_in_no_picture() {
    let gpu = Gpu::software();
    let all = Textures::new(&gpu.device).unwrap();
    let tell = |o: usize, format: u32| Arc::downgrade(&made(&all, o, SIZE, format, 5));
    // (Another size at the same object, as above.)
    let let_go = |o: usize, format: u32, was: &Weak<Tex>| {
        made(&all, o, [64, 64], format, 5);
        assert!(was.upgrade().is_some());
    };

    for gone in 0..3 {
        let objects = [(0x100usize, 28u32), (0x200, 41), (0x300, 34)];
        let textures = objects.map(|(o, format)| tell(o, format));
        let told = Told { water: Some(water::Water { frame: 100, textures: textures.clone(), rougher: 0.1 }), ..Default::default() };
        assert!(water::look(&told, SIZE, 100).unwrap().is_some());
        let_go(objects[gone].0, objects[gone].1, &textures[gone]);
        assert!(water::look(&told, SIZE, 100).unwrap().is_none(), "water's {gone}");
    }

    for gone in 0..3 {
        let objects = [(0x400usize, 17u32), (0x500, 34), (0x600, 42)];
        let textures = objects.map(|(o, format)| tell(o, format));
        let [layer, far, whose] = textures.clone();
        let told = Told { glass: Some(glass::Glass { frame: 100, layer, far, whose: Some(whose) }), ..Default::default() };
        assert!(glass::look(&told, SIZE, 100).unwrap().unwrap().whose.is_some());
        let_go(objects[gone].0, objects[gone].1, &textures[gone]);
        // (Whose the rays are can be missing.)
        let pane = glass::look(&told, SIZE, 100).unwrap();
        assert_eq!(pane.map(|p| p.whose.is_some()), (gone == 2).then_some(false), "glass's {gone}");
    }
}

#[test]
fn what_was_told_becomes_the_guides_of_the_picture_it_fits() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let [colour, facing, head_on] = [0x100usize, 0x200, 0x300].map(|o| made(&all, o, SIZE, 28, 5));
    let (depth, vectors) = (made(&all, 0x400, SIZE, 20, 2), made(&all, 0x500, SIZE, 34, 5));
    let (far, whose) = (made(&all, 0x600, SIZE, 34, 5), made(&all, 0x700, SIZE, 42, 5));
    let view = View::of(&constants(0.0, [0.0; 2], 0.1)).unwrap();
    let wanted = Wanted { render: SIZE, jitter: [0.0; 2], depth: &depth, vectors: &vectors, hdr: true, vectors_at_output: false };

    // The more is told, the later it fails.
    let mut told = Told::default();
    let why = |told: &Told, w: &Wanted, now| look(told, w, now, false).err().unwrap_or_default();
    assert!(why(&told, &wanted, 100).contains("surfaces are not found"));
    let weak = |t: &Arc<Tex>| Arc::downgrade(t);
    told.surfaces.push_back(Surfaces { frame: 100, depth: depth.id, size: SIZE, textures: [weak(&colour), weak(&facing), weak(&head_on)] });
    assert!(why(&told, &wanted, 100).contains("camera"));
    let other = View { jitter: [0.5, 0.5], ..view };
    for (frame, view) in [(99, view), (100, other)] {
        told.cameras.push_back(Camera { frame, depth: depth.id, size: SIZE, drawn: true, view });
    }
    assert!(why(&told, &wanted, 100).contains("mirrored"));
    // (One that was used before goes on without for a while.)
    assert!(look(&told, &wanted, 100, true).is_ok_and(|f| f.mirrored.is_none()));
    told.mirrored.push_back(Mirrored { frame: 100, depth: depth.id, size: SIZE, textures: [weak(&far), weak(&whose)] });
    assert!(why(&told, &wanted, 100 + FRESH + 1).contains("surfaces are not found"));
    assert!(why(&told, &Wanted { hdr: false, ..wanted }, 100).contains("light"));
    let found = look(&told, &wanted, 100, false).unwrap();
    // The camera that moved the picture so, not the last one.
    assert!(found.view == view && found.textures().count() == 5);

    // Up (0, 0, 1 is the middle of both numbers; red: how smooth), a sky in the first row, one ray that hit something.
    // (Skin, the kind with a scaled number and any other one, with a colour in place of how much they mirror.)
    const KINDS: [u32; 3] = [21, 6, 20];
    let kind = |y: u32| y.checked_sub(6).and_then(|n| KINDS.get(n as usize));
    fill(&gpu, &colour, DXGI_FORMAT_R8G8B8A8_UNORM, 4, |_, y| if y == 0 { 0 } else { kind(y).unwrap_or(&0xff) << 24 | 0xff });
    fill(&gpu, &facing, DXGI_FORMAT_R8G8B8A8_UNORM, 4, |_, y| if y == 0 { 0 } else { (0x800 << 12 | if y == 12 { 0xfff } else { 0x800 }) << 8 | 0x40 });
    fill(&gpu, &head_on, DXGI_FORMAT_R8G8B8A8_UNORM, 4, |_, y| if y == 0 { 0 } else if kind(y).is_some() { 0xffff_0080 } else { 0xff80_8080 });
    fill(&gpu, &far, DXGI_FORMAT_R16G16_FLOAT, 4, |x, y| if (x, y) == (20, 10) { 0x4900 } else { 0 });
    fill(&gpu, &whose, DXGI_FORMAT_R32_UINT, 4, |x, _| if x < 8 { 0x2000_0000 } else { 0 });
    fill(&gpu, &depth, DXGI_FORMAT_R32_TYPELESS, 4, |_, _| 0.01f32.to_bits());
    let mut guides = None;
    let _one = held(&ONE);
    let mut moves = [false; 2];
    // (Without the camera before this one nobody says how mirrored light moves.)
    for (before, moves) in [None, Some(&found.view)].into_iter().zip(&mut moves) {
        gpu.run(|l| {
            let (made, motion) = super::guides(&gpu.device, l, &found, SIZE, &Before { view: before, scale: [1.0; 2], traced: None }).unwrap();
            (guides, *moves) = (Some(made), motion.is_some());
        });
    }
    assert!(found.exact && moves == [false, true]);
    let read = |t: &ID3D12Resource, format: DXGI_FORMAT, bytes: u32| {
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(t, &buffer, format, SIZE, PITCH, false);
        let rows = gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into());
        move |x: u32, y: u32| -> Vec<f32> {
            let at = (y * PITCH + x * bytes) as usize;
            rows[at..at + bytes as usize].chunks_exact(2).map(|b| half(u16::from_le_bytes([b[0], b[1]]))).collect()
        }
    };
    let near = |a: &[f32], b: &[f32]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 2e-3);
    let [colours, mirrors, faces, hits] = guides.unwrap();
    let (colours, mirrors, faces) = (read(&colours, FORMATS[0], 8), read(&mirrors, FORMATS[1], 8), read(&faces, FORMATS[2], 8));
    let hits = read(&hits, FORMATS[3], 2);
    assert!(near(&colours(5, 0), &[0.5, 0.5, 0.5, 1.0]) && near(&mirrors(5, 0), &[0.0, 0.0, 0.0, 1.0]) && near(&faces(5, 0), &[0.0; 4]) && hits(5, 0)[0] > 65000.0);
    assert!(near(&colours(5, 5), &[1.0, 0.0, 0.0, 1.0]), "{:?}", colours(5, 5));
    assert!(near(&faces(5, 5), &[0.0, 0.0, 1.0, 1.0 - 64.0 / 255.0]), "{:?}", faces(5, 5));
    // (All of the lower number is along x.)
    assert!(near(&faces(5, 12), &[1.0, 0.0, 0.0, 1.0 - 64.0 / 255.0]), "{:?}", faces(5, 12));
    let m = mirrors(5, 5);
    assert!(m[0] > 0.0 && m[0] < 1.0 && m[0] == m[1] && m[1] == m[2], "{m:?}");
    // Of skin only red says how much; the scaled number is that of what mirrors little; any other kind has its colour.
    let [skin, scaled, other] = [6, 7, 8].map(|y| mirrors(5, y));
    assert!(near(&skin, &m), "{skin:?}");
    assert!(scaled[0] > 0.0 && scaled[0] < 0.1 && scaled[0] == scaled[1] && scaled[1] == scaled[2], "{scaled:?}");
    assert!(other[2] > other[0] && other[0] > other[1], "{other:?}");
    // The hit itself, what lies beside it, and what nobody traced.
    assert_eq!([hits(20, 10)[0], hits(21, 10)[0], hits(26, 10)[0], hits(3, 10)[0]], [10.0, 10.0, 0.0, 0.0]);

    // A ray for each pixel. Columns: one that went 10, one the engine left out beside it, none, one that left the scene, left out beside that.
    let at = |x: u32| x as usize / 4;
    fill(&gpu, &far, DXGI_FORMAT_R16G16_FLOAT, 4, |x, _| [0x4900, 0, 0, 0xbc00, 0].get(at(x)).copied().unwrap_or(0));
    fill(&gpu, &whose, DXGI_FORMAT_R32_UINT, 4, |x, _| [0x8000_0000, 0xa000_0000, u32::MAX, 0x8000_0000, 0xa000_0000].get(at(x)).copied().unwrap_or(u32::MAX));
    let hits_of = |raw: bool| {
        let found = Found { raw, ..look(&told, &wanted, 100, false).unwrap() };
        let mut made = None;
        gpu.run(|l| made = Some(super::guides(&gpu.device, l, &found, SIZE, &Before { view: None, scale: [1.0; 2], traced: None }).unwrap().0));
        let hits = read(&made.unwrap()[3], FORMATS[3], 2);
        [1, 4, 9, 13, 16].map(|x| hits(x, 5)[0])
    };
    assert_eq!(hits_of(true), [10.0, 10.0, 0.0, 65504.0, 65504.0]);
    // (Without: nothing for those left out, nor for what is far away.)
    assert_eq!(hits_of(false), [10.0, 0.0, 0.0, 0.0, 0.0]);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Grey light as the engine's samples have it (11, 11 and 10 bits), and the brightness of what it writes (9, 9, 9 and 5 bits).
fn grey(power: u32) -> u32 {
    let e = 15 + power;
    e << 6 | e << 17 | e << 27
}

fn bright(word: u32) -> f32 {
    (word & 511) as f32 * 2f32.powi((word >> 27) as i32 - 24)
}

#[test]
fn mirrored_light_is_as_bright_as_the_engine_makes_it() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let (samples, exposure) = (made(&all, 0x100, SIZE, 26, 5), made(&all, 0x200, SIZE, 41, 5));
    let [rays, lit] = [0x300usize, 0x400].map(|o| made(&all, o, SIZE, 42, 5));
    let material = made(&all, 0x500, SIZE, 28, 5);
    fill(&gpu, &exposure, DXGI_FORMAT_R32_FLOAT, 4, |_, _| 1f32.to_bits());
    // (All face up and are as rough: 0, 0, 1 is the middle of both numbers.)
    fill(&gpu, &material, DXGI_FORMAT_R8G8B8A8_UNORM, 4, |_, _| 0x4000_0000 | 0x800 << 12 | 0x800);
    // One without a ray in the first column, one the engine left out in the second.
    fill(&gpu, &rays, DXGI_FORMAT_R32_UINT, 4, |x, _| [u32::MAX, 0xa000_0001].get(x as usize).copied().unwrap_or(0x8000_0001));
    let scales = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&scales, 0, &[2f32.to_le_bytes(), 0.5f32.to_le_bytes()].concat());
    // SAFETY: a plain question.
    let at = unsafe { scales.GetGPUVirtualAddress() };
    let endless = std::cell::Cell::new(energy::BRIGHTEST);
    let run = |light: &dyn Fn(u32, u32) -> u32, scales: u64| {
        fill(&gpu, &samples, DXGI_FORMAT_R11G11B10_FLOAT, 4, light);
        fill(&gpu, &lit, DXGI_FORMAT_R32_UINT, 4, |_, _| 7);
        let own = if scales == 0 { [2f32.to_bits(), 0.5f32.to_bits(), 1] } else { [0; 3] };
        let words = [1f32.to_bits(), 1f32.to_bits(), 4f32.to_bits(), 0x1688, own[0], own[1], own[2], endless.get().to_bits()];
        let l = energy::Lit { samples: &samples, rays: &rays, material: (&material, 28), exposure: &exposure, lit: &lit, scales, words, grain: None };
        gpu.run(|list| energy::record(&gpu.device, list, &l).unwrap());
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(&lit.resource, &buffer, DXGI_FORMAT_R32_UINT, SIZE, PITCH, false);
        let rows = gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into());
        move |x: u32, y: u32| {
            let at = (y * PITCH + 4 * x) as usize;
            u32::from_le_bytes(rows[at..at + 4].try_into().unwrap())
        }
    };
    for from in [at, 0] {
        // What is as bright everywhere stays so; what no ray of this picture is behind is the engine's.
        let even = run(&|_, _| grey(2), from);
        for y in 0..SIZE[1] {
            assert_eq!([even(0, y), even(1, y)], [7, 7]);
            assert!((2..SIZE[0]).all(|x| (bright(even(x, y)) - 4.0).abs() < 0.05), "row {y}: {}", bright(even(9, y)));
        }
        // One bright point in sixteen: the mean is far below the plain one, and above the dark ones'.
        let spots = run(&|x, y| if x % 4 == 0 && y % 4 == 0 { grey(6) } else { grey(0) }, from);
        let points: Vec<f32> = (0..SIZE[1]).flat_map(|y| (2..SIZE[0]).map(move |x| (x, y))).map(|(x, y)| bright(spots(x, y))).collect();
        let mean = points.iter().sum::<f32>() / points.len() as f32;
        let plain = (0..SIZE[1]).flat_map(|y| (2..SIZE[0]).map(move |x| (x, y))).map(|(x, y)| if x % 4 == 0 && y % 4 == 0 { 64.0 } else { 1.0 }).sum::<f32>() / points.len() as f32;
        assert!(mean > 1.0 && mean < 0.6 * plain, "{mean} of {plain}");
        assert!(bright(spots(8, 8)) < 32.0 && bright(spots(8, 8)) > bright(spots(9, 9)), "{} beside {}", bright(spots(8, 8)), bright(spots(9, 9)));
    }
    // Light without end is the brightest there is, everywhere and in a single point; what is no number stays black.
    let (without_end, no_number) = (grey(16), grey(16) | 1 | 1 << 11 | 1 << 22);
    let all_of_it = run(&|_, _| without_end, at);
    assert!((2..SIZE[0]).all(|x| (bright(all_of_it(x, 9)) / energy::BRIGHTEST - 1.0).abs() < 0.01), "{}", bright(all_of_it(9, 9)));
    let spot = |of: u32| {
        let picture = run(&move |x, y| if (x, y) == (8, 8) { of } else { grey(0) }, at);
        (bright(picture(8, 8)), bright(picture(9, 9)))
    };
    let (point, beside) = spot(without_end);
    assert!(point > 1.0 && beside > 0.0, "{point} beside {beside}");
    assert!((spot(grey(15)).0 / point - 1.0).abs() < 0.1, "{} and {point}", spot(grey(15)).0);
    assert_eq!(spot(no_number).0, 0.0);
    endless.set(0.0);
    assert_eq!(spot(without_end).0, 0.0);
    // Scales that are numbers and whose product is none: all of it is the engine's.
    fill(&gpu, &exposure, DXGI_FORMAT_R32_FLOAT, 4, |_, _| f32::MAX.to_bits());
    let none = run(&|_, _| grey(2), at);
    assert!((0..SIZE[1]).all(|y| (0..SIZE[0]).all(|x| none(x, y) == 7)));
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

const FLOOR: [u32; 2] = [96, 80];

/// A floor of 3 metres from the eye in a picture a right angle wide, as the resolve leaves it: with its grain, and without.
struct Floor {
    /// The light of each point's ray, by a power of two.
    light: fn(u32, u32) -> u32,
    /// Its surface: how rough in the highest byte, the way it faces below.
    surface: Box<dyn Fn(u32) -> u32>,
    ray: f32,
    /// The camera's numbers are in memory of the card's.
    on_the_card: bool,
}

const UP: u32 = 0x800 << 12 | 0x800;

/// Three rays in ten find a lamp.
fn lamps(x: u32, y: u32) -> u32 {
    let mut n = (y * FLOOR[0] + x + 1).wrapping_mul(0x9e37_79b9);
    n = (n ^ (n >> 16)).wrapping_mul(0x7feb_352d);
    n = (n ^ (n >> 15)).wrapping_mul(0x846c_a68b);
    if (n ^ (n >> 16)) % 10 < 3 { 4 } else { 0 }
}

impl Floor {
    fn rough(roughness: f32) -> Floor {
        let rough = ((roughness * 255.0) as u32) << 24;
        Floor { light: lamps, surface: Box::new(move |_| rough | UP), ray: 5.0, on_the_card: false }
    }

    fn shown(&self, gpu: &Gpu, grain: bool) -> Vec<u32> {
        const PITCH: u32 = 512;
        // (The texture between the two averages is one for all who record them.)
        static ALONE: Mutex<()> = Mutex::new(());
        let _alone = held(&ALONE);
        let all = Textures::new(&gpu.device).unwrap();
        let bytes = (PITCH * FLOOR[1]) as usize;
        let filled = |object: usize, kind: u32, flags: u32, format: DXGI_FORMAT, texel: &dyn Fn(u32, u32) -> u32| {
            let tex = made(&all, object, FLOOR, kind, flags);
            let mut rows = vec![0u8; bytes];
            for (x, y) in (0..FLOOR[1]).flat_map(|y| (0..FLOOR[0]).map(move |x| (x, y))) {
                rows[(y * PITCH + 4 * x) as usize..][..4].copy_from_slice(&texel(x, y).to_le_bytes());
            }
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes as u64, D3D12_RESOURCE_FLAG_NONE);
            gpu.write_buffer(&buffer, 0, &rows);
            gpu.copy_rows(&tex.resource, &buffer, format, FLOOR, PITCH, true);
            tex
        };
        let samples = filled(0x100, 26, 5, DXGI_FORMAT_R11G11B10_FLOAT, &|x, y| grey((self.light)(x, y)));
        let exposure = filled(0x200, 41, 5, DXGI_FORMAT_R32_FLOAT, &|_, _| 1f32.to_bits());
        // (No ray in the first column: it keeps the engine's.)
        let rays = filled(0x300, 42, 5, DXGI_FORMAT_R32_UINT, &|x, _| if x == 0 { u32::MAX } else { 0x8000_0001 });
        let lit = filled(0x400, 42, 5, DXGI_FORMAT_R32_UINT, &|_, _| 7);
        let material = filled(0x500, 28, 5, DXGI_FORMAT_R8G8B8A8_UNORM, &|x, _| (self.surface)(x));
        let depth = filled(0x600, 41, 5, DXGI_FORMAT_R32_FLOAT, &|_, _| 0);
        // (The sign says nothing.)
        let went = filled(0x700, 41, 5, DXGI_FORMAT_R32_FLOAT, &|x, _| if x % 2 == 0 { self.ray } else { -self.ray }.to_bits());
        let words = [0.7f32.to_bits(), 0.2f32.to_bits(), 8f32.to_bits(), 0x1688, 1f32.to_bits(), 1f32.to_bits(), 1, energy::BRIGHTEST.to_bits()];
        let numbers = [3.0f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let there = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&there, 16, &numbers.map(f32::to_le_bytes).concat());
        // SAFETY: a plain question.
        let at = unsafe { there.GetGPUVirtualAddress() } + 16;
        let camera = if self.on_the_card { energy::Camera::At(at) } else { energy::Camera::Here(numbers) };
        let grain = grain.then_some(energy::Grain { depth: &depth, went: &went, camera });
        let l = energy::Lit { samples: &samples, rays: &rays, material: (&material, 28), exposure: &exposure, lit: &lit, scales: 0, words, grain };
        gpu.run(|list| energy::record(&gpu.device, list, &l).unwrap());
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes as u64, D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(&lit.resource, &buffer, DXGI_FORMAT_R32_UINT, FLOOR, PITCH, false);
        let rows = gpu.read_buffer(&buffer, 0, bytes as u64);
        let word = |x: u32, y: u32| u32::from_le_bytes(rows[(y * PITCH + 4 * x) as usize..][..4].try_into().unwrap());
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
        (0..FLOOR[1]).flat_map(|y| (0..FLOOR[0]).map(move |x| (x, y))).map(|(x, y)| word(x, y)).collect()
    }
}

/// The mean of the light away from the edges, and how far points are from it.
fn mean_and_grain(shown: &[u32]) -> [f32; 2] {
    let inside = |i: usize| (12..84).contains(&(i % FLOOR[0] as usize)) && (12..68).contains(&(i / FLOOR[0] as usize));
    let light: Vec<f32> = shown.iter().enumerate().filter(|(i, _)| inside(*i)).map(|(_, w)| bright(*w)).collect();
    let mean = light.iter().sum::<f32>() / light.len() as f32;
    [mean, (light.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / light.len() as f32).sqrt()]
}

/// The software adapter, and the card where tests may use it.
fn both() -> impl Iterator<Item = Gpu> {
    std::iter::once(Gpu::software()).chain(Gpu::get())
}

#[test]
fn a_dull_floor_loses_its_grain_and_keeps_its_light() {
    // (By one average, and by both.)
    for gpu in both() {
        for (roughness, left) in [(0.3, 0.4), (0.6, 0.2)] {
            let floor = Floor::rough(roughness);
            let (raw, shown) = (floor.shown(&gpu, false), floor.shown(&gpu, true));
            let [[light, grain], [light_after, grain_after]] = [&raw, &shown].map(|s| mean_and_grain(s));
            println!("roughness {roughness}: light {light} {light_after}, grain {grain} {grain_after}");
            assert!((light_after / light - 1.0).abs() < 0.015, "{light} of light became {light_after}");
            assert!(grain_after < left * grain, "{grain} of grain became {grain_after}");
            assert!(shown == Floor { on_the_card: true, ..floor }.shown(&gpu, true), "wherever the camera's numbers are");
            assert!((0..FLOOR[1]).all(|y| shown[(y * FLOOR[0]) as usize] == 7), "a point without a ray has the engine's");
        }
    }
}

/// A mirror, and what a dull thing mirrors where it touches it.
#[test]
fn what_mirrors_sharply_is_as_its_rays_gave_it_to_the_bit() {
    for gpu in both() {
        for floor in [Floor::rough(0.05), Floor { ray: 0.0625, ..Floor::rough(0.6) }] {
            assert!(floor.shown(&gpu, false) == floor.shown(&gpu, true));
        }
    }
}

#[test]
fn no_surfaces_light_goes_over_the_edge_to_another() {
    for gpu in both() {
        for rough in [76u32, 153] {
            for other in [rough << 24 | 0x800 << 12 | 0xc80, (rough + 40) << 24 | UP] {
                let surface = Box::new(move |x: u32| if x < 40 { rough << 24 | UP } else { other });
                let floor = Floor { light: |x, _| if x < 40 { 4 } else { 0 }, surface, ray: 5.0, on_the_card: true };
                for (i, word) in floor.shown(&gpu, true).into_iter().enumerate() {
                    let own = match i % FLOOR[0] as usize {
                        0 => continue,
                        1..40 => 16.0,
                        _ => 1.0,
                    };
                    assert!((bright(word) / own - 1.0).abs() < 0.01, "{other:#x}, point {i}: {}, not {own}", bright(word));
                }
            }
        }
    }
}

#[test]
fn glass_and_water_mirror_by_each_points_own_ray() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let samples = made(&all, 0x100, SIZE, 26, 5);
    let [rays, lit] = [0x200usize, 0x300].map(|o| made(&all, o, SIZE, 42, 5));
    let coarse = made(&all, 0x400, SIZE.map(|s| s / 2), 42, 5);
    assert!(own::fits(&samples, &rays, &lit).is_ok());
    assert!(own::fits(&samples, &coarse, &lit).is_err_and(|why| why.contains("the engine writes [32, 16]")));
    assert!(own::fits(&samples, &samples, &lit).is_err_and(|why| why.contains("formats")));
    assert_eq!(own::after(Some(0x4031_c6c0_5fa7_ec48)), None);

    // Every point another light than its neighbours; one too bright to be true. In the first column no ray, in the second one left out.
    fill(&gpu, &samples, DXGI_FORMAT_R11G11B10_FLOAT, 4, |x, y| if x == 5 { grey(6) } else { grey((x + y) % 4) });
    fill(&gpu, &rays, DXGI_FORMAT_R32_UINT, 4, |x, _| [u32::MAX, 0xa000_0001].get(x as usize).copied().unwrap_or(0x8000_0001));
    for (resolve, second) in [(0x1069_ceb5_74bc_92ca, None), (0x441c_0b39_40dd_fa2d, Some(7))] {
        fill(&gpu, &lit, DXGI_FORMAT_R32_UINT, 4, |_, _| 7);
        let filled = own::after(Some(resolve)).unwrap();
        gpu.run(|list| own::record(&gpu.device, list, &samples, &rays, &lit, filled).unwrap());
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(&lit.resource, &buffer, DXGI_FORMAT_R32_UINT, SIZE, PITCH, false);
        let rows = gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into());
        for (x, y) in (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))) {
            let at = (y * PITCH + 4 * x) as usize;
            let word = u32::from_le_bytes(rows[at..at + 4].try_into().unwrap());
            match (x, second) {
                (0, _) => assert_eq!(word, 7),
                (1, Some(kept)) => assert_eq!(word, kept),
                // (Its limit, not black.)
                (5, _) => assert_eq!(bright(word), 48.0),
                _ => assert_eq!(bright(word), 2f32.powi(((x + y) % 4) as i32), "{x} {y}"),
            }
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// What a sunlit cloud mirrors is far brighter than what stands before it, and it is not black.
#[test]
fn a_bright_cloud_is_mirrored_and_not_black() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let samples = made(&all, 0x100, SIZE, 26, 5);
    let [rays, lit] = [0x200usize, 0x300].map(|o| made(&all, o, SIZE, 42, 5));
    // A cloud of 256 from the 16th column on, so bright in one point that the format has no number for it; what is no number; an endless one alone.
    let (endless, none) = (grey(16), grey(16) | 1);
    fill(&gpu, &samples, DXGI_FORMAT_R11G11B10_FLOAT, 4, |x, y| match (x, y) {
        (20, 8) | (4, 4) => endless,
        (8, 8) => none,
        (16.., _) => grey(8),
        _ => grey(1),
    });
    fill(&gpu, &rays, DXGI_FORMAT_R32_UINT, 4, |_, _| 0x8000_0001);
    fill(&gpu, &lit, DXGI_FORMAT_R32_UINT, 4, |_, _| 7);
    gpu.run(|list| own::record(&gpu.device, list, &samples, &rays, &lit, 0).unwrap());
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&lit.resource, &buffer, DXGI_FORMAT_R32_UINT, SIZE, PITCH, false);
    let rows = gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into());
    let at = |x: u32, y: u32| bright(u32::from_le_bytes(rows[(y * PITCH + 4 * x) as usize..][..4].try_into().unwrap()));
    for (x, y) in (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))) {
        let light = at(x, y);
        match (x, y) {
            (20, 8) => assert_eq!(light, 256.0, "as bright as the cloud around it"),
            (4, 4) => assert_eq!(light, 48.0),
            (8, 8) => assert_eq!(light, 0.0),
            (16, _) => assert!(light > 100.0 && light <= 256.0, "{x} {y}: {light}"),
            (17.., _) => assert_eq!(light, 256.0, "{x} {y}"),
            _ => assert_eq!(light, 2.0, "{x} {y}"),
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A texture of the guides, as numbers.
fn numbers(gpu: &Gpu, t: &ID3D12Resource, format: DXGI_FORMAT, bytes: u32) -> impl Fn(u32, u32) -> Vec<f32> + use<> {
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(t, &buffer, format, SIZE, PITCH, false);
    let rows = gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into());
    move |x, y| {
        let at = (y * PITCH + x * bytes) as usize;
        rows[at..at + bytes as usize].chunks_exact(2).map(|b| half(u16::from_le_bytes([b[0], b[1]]))).collect()
    }
}

/// A texture of four or eight bytes a point.
fn fill_wide(gpu: &Gpu, tex: &ID3D12Resource, format: DXGI_FORMAT, texel: impl Fn(u32, u32) -> Vec<u8>) {
    let mut rows = vec![0u8; (PITCH * SIZE[1]) as usize];
    for (x, y) in (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))) {
        let point = texel(x, y);
        let at = y as usize * PITCH as usize + x as usize * point.len();
        rows[at..at + point.len()].copy_from_slice(&point);
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(tex, &buffer, format, SIZE, PITCH, true);
}

fn halves(v: [u16; 4]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The guides before anything stands before the surfaces: colours of 1, nothing mirrored, facing right, as rough as can be, no ray.
fn plain_guides(gpu: &Gpu) -> Guides {
    let guides = FORMATS.map(|f| texture(&gpu.device, SIZE, f).unwrap());
    for (guide, v) in guides.iter().zip([[0x3c00; 4], [0, 0, 0, 0x3c00], [0x3c00, 0, 0, 0x3c00]]) {
        fill_wide(gpu, guide, FORMATS[0], |_, _| halves(v));
    }
    fill_wide(gpu, &guides[3], FORMATS[3], |_, _| vec![0; 2]);
    guides
}

#[test]
fn glass_has_guides_of_its_own() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let (layer, far) = (made(&all, 0x100, SIZE, 17, 5), made(&all, 0x200, SIZE, 34, 5));
    let (whose, depth) = (made(&all, 0x300, SIZE, 42, 5), made(&all, 0x400, SIZE, 20, 2));
    let view = View::of(&constants(0.0, [0.0; 2], 0.1)).unwrap();

    // What was told counts for a while, for a picture of its size, and in the formats it has.
    let mut told = Told::default();
    let weak = |t: &Arc<Tex>| Arc::downgrade(t);
    assert!(glass::look(&told, SIZE, 100).is_ok_and(|p| p.is_none()));
    told.glass = Some(glass::Glass { frame: 100, layer: weak(&layer), far: weak(&far), whose: Some(weak(&whose)) });
    assert!(glass::look(&told, SIZE, 100 + FRESH + 1).is_ok_and(|p| p.is_none()));
    assert!(glass::look(&told, [64, 32], 100).is_err_and(|why| why.contains("the picture is [64, 32]")));
    told.glass.as_mut().unwrap().layer = weak(&whose);
    assert!(glass::look(&told, SIZE, 100).is_err_and(|why| why.contains("formats")));
    told.glass.as_mut().unwrap().layer = weak(&layer);
    let pane = glass::look(&told, SIZE, 100).unwrap().unwrap();
    assert_eq!(pane.textures().count(), 3);

    // Columns: no glass, glass behind the surface, glass whose ray went 10, one that left the scene, one the engine left out beside that.
    let at = |x: u32| [0u32, 1, 2, 3, 4].get(x as usize / 4).copied().unwrap_or(0);
    fill_wide(&gpu, &layer.resource, DXGI_FORMAT_R32G32_UINT, |x, _| {
        let pane = 0x0800_0000 | 0x800 << 12 | 0x800;
        let (first, near) = [(0u32, 0f32), (pane, 0.005), (pane, 0.02), (pane, 0.02), (pane, 0.02)][at(x) as usize];
        [first.to_le_bytes(), near.to_le_bytes()].concat()
    });
    fill(&gpu, &depth, DXGI_FORMAT_R32_TYPELESS, 4, |_, _| 0.01f32.to_bits());
    // (And what is no number, in the last rows.)
    fill(&gpu, &far, DXGI_FORMAT_R16G16_FLOAT, 4, |x, y| if y >= 9 { 0x7e00 } else { [0, 0x4900, 0x4900, 0xbc00, 0x4900][at(x) as usize] });
    fill(&gpu, &whose, DXGI_FORMAT_R32_UINT, 4, |x, _| if at(x) == 4 { 0xa000_0000 } else { 0x8000_0000 });
    let guides = plain_guides(&gpu);
    let reflector = texture(&gpu.device, SIZE, glass::DEPTH).unwrap();
    gpu.run(|l| {
        guides.iter().chain([&reflector]).for_each(|g| turn(l, g, Is::Home, Is::Written));
        glass::record(&gpu.device, l, &pane, &view, (&depth.resource, DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS), &guides, &reflector, SIZE).unwrap();
        guides.iter().chain([&reflector]).for_each(|g| turn(l, g, Is::Written, Is::Home));
    });
    let [colours, mirrors, faces] = [0, 1, 2].map(|i| numbers(&gpu, &guides[i], FORMATS[i], 8));
    let hits = numbers(&gpu, &guides[3], FORMATS[3], 2);
    // No glass, or behind the surface: all as it was.
    for x in [1, 5] {
        assert_eq!((colours(x, 5), mirrors(x, 5), faces(x, 5), hits(x, 5)), (vec![1.0; 4], vec![0.0, 0.0, 0.0, 1.0], vec![1.0, 0.0, 0.0, 1.0], vec![0.0]));
    }
    let f = faces(9, 5);
    assert!(f[0].abs() < 2e-3 && f[1].abs() < 2e-3 && f[2] > 0.99 && (f[3] - 8.0 / 31.0).abs() < 1e-3, "{f:?}");
    let (m, c) = (mirrors(9, 5)[0], colours(9, 5)[0]);
    assert!(m > 0.01 && m < 0.2 && c > 0.3 && c < 0.8, "{m} {c}");
    // Far away; and what the engine left out takes its neighbour's.
    assert_eq!([hits(9, 5)[0], hits(13, 5)[0], hits(16, 5)[0]], [10.0, 65504.0, 65504.0]);
    assert_eq!(hits(9, 13), [0.0]);
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&reflector, &buffer, glass::DEPTH, SIZE, PITCH, false);
    let rows = gpu.read_buffer(&buffer, 0, PITCH.into());
    let near = |x: usize| f32::from_le_bytes(rows[4 * x..4 * x + 4].try_into().unwrap());
    assert_eq!([near(1), near(5), near(9)], [0.01, 0.01, 0.02]);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn a_point_is_found_in_the_picture_before() {
    let view = |eye: [f32; 3], angle: f32| View { eye, ..View::of(&constants(angle, [0.0; 2], 0.1)).unwrap() };
    let (now, before) = (view([10.0, 0.0, 0.0], 0.0), view([12.0, 1.0, 0.0], 0.7));
    let seen = |v: &View, p: [f32; 3]| -> [f32; 4] {
        let m = v.of_world();
        let at: [f32; 4] = std::array::from_fn(|c| (0..3).map(|r| p[r] * m[r][c]).sum::<f32>() + m[3][c]);
        std::array::from_fn(|c| (0..4).map(|r| at[r] * v.projection[r][c]).sum())
    };
    let (here, there) = (seen(&now, [13.0, 1.0, -4.0]), seen(&before, [13.0, 1.0, -4.0]));
    let m = motion::to_before(&now, &before);
    let moved: [f32; 4] = std::array::from_fn(|c| (0..4).map(|r| here[r] * m[r][c]).sum());
    assert!(moved.iter().zip(there).all(|(a, b)| (a - b).abs() < 1e-3), "{moved:?} and {there:?}");
}

#[test]
fn mirrored_things_move_as_they_do_behind_the_mirror() {
    let Some(gpu) = Gpu::get() else { return };
    let _one = held(&ONE);
    // A mirror 10 away, right across, that shows what is 10 before it; its first columns are rough. The eye went 1 to the right.
    let guides = plain_guides(&gpu);
    fill_wide(&gpu, &guides[2], FORMATS[2], |x, _| halves([0, 0, 0x3c00, if x < 8 { 0x3b00 } else { 0 }]));
    fill_wide(&gpu, &guides[3], FORMATS[3], |_, _| 0x4900u16.to_le_bytes().to_vec());
    let depth = texture(&gpu.device, SIZE, DXGI_FORMAT_R32_FLOAT).unwrap();
    fill_wide(&gpu, &depth, DXGI_FORMAT_R32_FLOAT, |_, _| 0.01f32.to_le_bytes().to_vec());
    let vectors = texture(&gpu.device, SIZE, DXGI_FORMAT_R16G16_FLOAT).unwrap();
    fill_wide(&gpu, &vectors, DXGI_FORMAT_R16G16_FLOAT, |_, _| [0x4200u16, 0].iter().flat_map(|v| v.to_le_bytes()).collect());
    let now = View::of(&constants(0.0, [0.0; 2], 0.1)).unwrap();
    let before = View { eye: [now.eye[0] - 1.0, now.eye[1], now.eye[2]], ..now };

    // Every ray hit the second of two things, which went half as far as the eye. (Places are counted from the eye, and it was the first before.)
    let list = |things: [(f32, u32); 2]| {
        let words = things.iter().flat_map(|&(x, of)| [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits).into_iter().chain([0xff << 24, 0, of, 1]));
        let bytes: Vec<u8> = words.flat_map(u32::to_le_bytes).collect();
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&buffer, 0, &bytes);
        buffer
    };
    let (first, second) = (list([(2.5, 0x500), (50.0, 0x600)]), list([(51.0, 0x600), (2.0, 0x500)]));
    let hits = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(SIZE[0] * SIZE[1] * 12), D3D12_RESOURCE_FLAG_NONE);
    let hit: Vec<u8> = (0..SIZE[0] * SIZE[1]).flat_map(|_| [0u32, 1 << 17, 0x8000_0000]).flat_map(u32::to_le_bytes).collect();
    gpu.write_buffer(&hits, 0, &hit);
    // SAFETY: plain questions.
    let [first_at, second_at, hits_at] = [&first, &second, &hits].map(|b| unsafe { b.GetGPUVirtualAddress() });

    let to = texture(&gpu.device, SIZE, motion::FORMAT).unwrap();
    let made = |before: Option<&View>, hits: u64| {
        gpu.run(|l| {
            objects::take(&gpu.device, l, first_at, 2).unwrap();
            objects::pair(&gpu.device, l, now.eye, None).unwrap();
        });
        gpu.run(|l| {
            objects::take(&gpu.device, l, second_at, 2).unwrap();
            let seen = (&depth, DXGI_FORMAT_R32_FLOAT);
            let from = motion::From { reflector: seen, depth: seen, vectors: (&vectors, DXGI_FORMAT_R16G16_FLOAT), guides: &guides, hits };
            turn(l, &to, Is::Home, Is::Written);
            motion::record(&gpu.device, l, &from, &now, before, [1.0; 2], &to, SIZE).unwrap();
            turn(l, &to, Is::Written, Is::Home);
        });
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(&to, &buffer, motion::FORMAT, SIZE, PITCH, false);
        let rows = gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into());
        [2usize, 16].map(|x| [0, 4].map(|c| f32::from_le_bytes(rows[8 * PITCH as usize + 8 * x + c..][..4].try_into().unwrap())))
    };
    let near = |a: [f32; 2], x: f32| (a[0] - x).abs() < 0.01 && a[1].abs() < 0.01;
    // 1 to the side at 20 away, of 32 points at a width of 1.5; the engine's 3 where it is rough.
    let still = made(Some(&before), 0);
    assert!(near(still[0], 3.0) && near(still[1], 1.2), "{still:?}");
    let moving = made(Some(&before), hits_at);
    assert!(near(moving[0], 3.0) && near(moving[1], 0.6), "{moving:?}");
    let alone = made(None, hits_at);
    assert!(near(alone[1], 0.0), "{alone:?}");
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A thing is found again whatever became of the instances around it: those with nothing in them, which no ray looks for, all name one structure, and are neither
/// anybody's partner nor in the way of who looks for his.
#[test]
fn a_thing_is_found_again_among_many_with_nothing_in_them() {
    let Some(gpu) = Gpu::get() else { return };
    let _one = held(&ONE);
    const NOTHING: u32 = 8000;
    let instance = |x: f32, mask: u32| [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits).into_iter().chain([mask << 24, 0, 0x500, 1]).collect::<Vec<_>>();
    // (It has the same address as they, so that it is in their bucket, where 512 are looked at. It was in the middle, 2.5 to the right; now it is the last, half a
    // metre on.)
    let nothing = |many: u32| vec![instance(0.0, 0); many as usize].concat();
    let lists = [[nothing(NOTHING / 2), instance(2.5, 0xff), nothing(NOTHING / 2)].concat(), [nothing(NOTHING), instance(2.0, 0xff)].concat()].map(|words| {
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 4 * words.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        gpu.write_buffer(&buffer, 0, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        buffer
    });
    for (list, before) in lists.iter().zip([None, Some([0.0; 3])]) {
        // SAFETY: a plain question.
        let at = unsafe { list.GetGPUVirtualAddress() };
        gpu.run(|l| {
            objects::take(&gpu.device, l, at, NOTHING + 1).unwrap();
            objects::pair(&gpu.device, l, [0.0; 3], before).unwrap();
        });
    }
    let of = |n: u32| gpu.read_buffer(&objects::written(), u64::from(16 + 96 * n), 96).chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<_>>();
    let (thing, nothing) = (of(NOTHING), of(7));
    assert_eq!((thing[3], thing[12 + 3]), (2.0, 2.5), "where it is, and where it was");
    assert_eq!((nothing[3], nothing[12 + 3]), (0.0, 0.0), "one with nothing in it is at rest");
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A broken patch of the picture gets the colour around it for raw reflections, too, no more than the most a point can have there; a picture all broken is
/// black.
#[test]
fn a_broken_patch_of_the_picture_gets_the_colour_around_it() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let whole = SIZE[0].max(SIZE[1]);
    // (A half's most is 65,504, a point's here 65,000, which a half keeps as 64,992.)
    let runs = [(3u32, 0x3800u16, 0.5f32), (7, 0x3800, 0.5), (3, 0x7bff, 64992.0), (whole, 0x3800, 0.0)];
    for broken in [0x7e00u16, 0x7c00] {
        for (wide, beside, wanted) in runs {
            let picture = made(&all, 0x100, SIZE, 10, 5);
            fill_wide(&gpu, &picture.resource, DXGI_FORMAT_R16G16B16A16_FLOAT, |x, y| {
                if x < wide && y < wide { halves([0x3c00, broken, 0x3c00, 0]) } else { halves([beside; 4]) }
            });
            let mut out = None;
            gpu.run(|l| out = super::light(&gpu.device, l, &picture, None, SIZE));
            let [clean, _] = out.unwrap();
            let clean = numbers(&gpu, &clean, light::FORMATS[0], 8);
            for (x, y) in (0..SIZE[0]).flat_map(|x| (0..SIZE[1]).map(move |y| (x, y))) {
                assert_eq!(clean(x, y)[..3], [wanted; 3], "{broken:#x}, {wide} wide: {x} {y}");
            }
        }
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn the_picture_is_cleaned_and_a_lone_spark_is_not_kept() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let (picture, mask) = (made(&all, 0x100, SIZE, 10, 5), made(&all, 0x200, SIZE, 61, 5));
    // A dark picture with a spark at (4, 4), light that is no light at (10, 4) on, and a bright patch from (20, 0) on.
    const ONE: u16 = 0x3c00;
    const SPARK: u16 = 0x5000;
    const NONE: u16 = 0x7e00;
    const ENDLESS: u16 = 0x7c00;
    const LESS: u16 = 0xc000;
    fill_wide(&gpu, &picture.resource, DXGI_FORMAT_R16G16B16A16_FLOAT, |x, y| {
        let v = match (x, y) {
            (4, 4) => SPARK,
            (10, 4) => NONE,
            (12, 4) => ENDLESS,
            (14, 4) => LESS,
            (20.., _) => SPARK,
            _ => ONE,
        };
        halves([v, v, v, 0])
    });
    fill(&gpu, &mask, DXGI_FORMAT_R8_UNORM, 1, |x, _| if x == 7 { 255 } else { 0 });
    let run = |mask: Option<&Tex>| {
        let mut out = None;
        gpu.run(|l| out = super::light(&gpu.device, l, &picture, mask, SIZE));
        let [clean, trust] = out.unwrap();
        let clean = numbers(&gpu, &clean, light::FORMATS[0], 8);
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(&trust, &buffer, light::FORMATS[1], SIZE, PITCH, false);
        let rows = gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into());
        (clean, move |x: u32, y: u32| rows[(y * PITCH + x) as usize])
    };
    let (clean, trust) = run(None);
    // (No number and endless light: what is around them. Less than nothing: nothing.)
    assert_eq!([4, 10, 12, 14, 25].map(|x| clean(x, 4)[0]), [32.0, 1.0, 1.0, 0.0, 32.0]);
    // (All of it, and no more than the most.)
    assert_eq!(trust(4, 4), 217);
    assert_eq!([trust(3, 4), trust(10, 4), trust(12, 4), trust(25, 4)], [0; 4]);
    // The engine's own mask goes before.
    let (_, trust) = run(Some(&mask));
    assert_eq!([trust(4, 4), trust(7, 4)], [0, 255]);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn the_menu_says_what_becomes_of_raw_reflections() {
    assert_eq!(raw_said(false, true, true), "Raw reflections are off");
    assert_eq!(raw_said(true, true, true), "Raw reflections: on");
    assert!(raw_said(true, true, false).contains("Ray Reconstruction does not make the pictures"));
    assert!(raw_said(true, false, true).contains("not there"));
}

#[test]
fn water_has_guides_of_its_own() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let (surface, deep) = (made(&all, 0x100, SIZE, 28, 5), made(&all, 0x200, SIZE, 41, 5));
    let (far, whose, depth) = (made(&all, 0x300, SIZE, 34, 5), made(&all, 0x400, SIZE, 42, 5), made(&all, 0x500, SIZE, 20, 2));
    let view = View::of(&constants(0.0, [0.0; 2], 0.1)).unwrap();
    let weak = |t: &Arc<Tex>| Arc::downgrade(t);
    let mut told = Told::default();
    assert!(water::look(&told, SIZE, 100).is_ok_and(|s| s.is_none()));
    told.water = Some(water::Water { frame: 100, textures: [weak(&surface), weak(&deep), weak(&far)], rougher: 0.1 });
    assert!(water::look(&told, SIZE, 100 + FRESH + 1).is_ok_and(|s| s.is_none()));
    assert!(water::look(&told, [64, 32], 100).is_err_and(|why| why.contains("the picture is [64, 32]")));
    // (Whose the rays are is told by another dispatch, and it goes without.)
    assert!(water::look(&told, SIZE, 100).unwrap().unwrap().whose.is_none());
    told.whose_water = Some((100, weak(&whose)));
    let sea = water::look(&told, SIZE, 100).unwrap().unwrap();
    assert_eq!(sea.textures().count(), 4);

    // Columns: none, water under the surface, water whose ray went 10, one that left the scene, one the engine left out beside that.
    let at = |x: u32| if x < 20 { x as usize / 4 } else { 0 };
    fill(&gpu, &surface, DXGI_FORMAT_R8G8B8A8_UNORM, 4, |x, y| if at(x) == 0 { 0 } else { 8 << 24 | 0x800 << 12 | if y == 12 { 0xfff } else { 0x800 } });
    fill(&gpu, &deep, DXGI_FORMAT_R32_FLOAT, 4, |x, _| [0f32, 0.005, 0.02, 0.02, 0.02][at(x)].to_bits());
    fill(&gpu, &depth, DXGI_FORMAT_R32_TYPELESS, 4, |_, _| 0.01f32.to_bits());
    // (And what is endless, in the last rows.)
    fill(&gpu, &far, DXGI_FORMAT_R16G16_FLOAT, 4, |x, y| if y >= 9 { 0x7c00 } else { [0, 0x4900, 0x4900, 0xbc00, 0x4900][at(x)] });
    fill(&gpu, &whose, DXGI_FORMAT_R32_UINT, 4, |x, _| if at(x) == 4 { 0xa000_0000 } else { 0x8000_0000 });
    let guides = plain_guides(&gpu);
    gpu.run(|l| {
        guides.iter().for_each(|g| turn(l, g, Is::Home, Is::Written));
        water::record(&gpu.device, l, &sea, &view, (&depth.resource, DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS), &guides, SIZE).unwrap();
        guides.iter().for_each(|g| turn(l, g, Is::Written, Is::Home));
    });
    let [colours, mirrors, faces] = [0, 1, 2].map(|i| numbers(&gpu, &guides[i], FORMATS[i], 8));
    let hits = numbers(&gpu, &guides[3], FORMATS[3], 2);
    for x in [1, 5] {
        assert_eq!((mirrors(x, 5), faces(x, 5), hits(x, 5)), (vec![0.0, 0.0, 0.0, 1.0], vec![1.0, 0.0, 0.0, 1.0], vec![0.0]));
    }
    let (f, m) = (faces(9, 5), mirrors(9, 5)[0]);
    assert!(f[0].abs() < 2e-3 && f[1].abs() < 2e-3 && f[2] > 0.99 && (f[3] - 8.0 / 63.0 - 0.1).abs() < 1e-3, "{f:?}");
    // (All of the lower number is along x.)
    let f = faces(9, 12);
    assert!(f[0] > 0.99 && f[1].abs() < 2e-3 && f[2].abs() < 2e-3, "{f:?}");
    assert!(m > 0.005 && m < 0.1 && colours(9, 5) == [1.0; 4], "{m}");
    assert_eq!([hits(9, 5)[0], hits(13, 5)[0], hits(16, 5)[0]], [10.0, 65504.0, 65504.0]);
    assert_eq!(hits(9, 13), [0.0]);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}
