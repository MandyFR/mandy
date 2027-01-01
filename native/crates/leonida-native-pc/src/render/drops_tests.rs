use super::super::generate::{self, plain as described};
use super::super::testgpu::{Gpu, committed};
use super::*;

/// The textures, larger than the picture in them, and neither a number of whole groups.
const SIZE: [u32; 2] = [122, 87];
const PICTURE: [u32; 2] = [115, 83];
const PITCH: u32 = 512;
/// As the engine keeps them.
const WAYS: DXGI_FORMAT = DXGI_FORMAT_R16G16_FLOAT;
/// (Kept as numbers that are half of a point across and a quarter down.)
const SCALE: [f32; 2] = [0.5, 0.25];

type Way = [f32; 2];

/// A number that half of a word holds whole.
fn half(v: f32) -> u16 {
    let bits = v.to_bits();
    if v == 0.0 { 0 } else { (bits >> 16 & 0x8000 | ((bits >> 23 & 0xff) - 112) << 10 | bits >> 13 & 0x3ff) as u16 }
}

fn whole(h: u16) -> f32 {
    let h = u32::from(h);
    if h & 0x7fff == 0 { 0.0 } else { f32::from_bits((h & 0x8000) << 16 | ((h >> 10 & 31) + 112) << 23 | (h & 0x3ff) << 13) }
}

fn points() -> impl Iterator<Item = (u32, u32)> {
    (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y)))
}

/// One test at a time: there is one program and one texture of ours. (Its device is that of all of these tests.)
static ONE: Mutex<()> = Mutex::new(());

/// The program is asked for and waited for.
fn there(device: &ID3D12Device) {
    soon(device, super::super::dlss::held(&ALL).get_or_insert_default());
    let since = Instant::now();
    while !matches!(super::super::dlss::held(&ALL).as_ref().unwrap().program, Program::There(_)) {
        assert!(since.elapsed() < Duration::from_secs(30), "the program does not come");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// What comes of these ways, all of the texture.
fn through(gpu: &Gpu, went: &dyn Fn(u32, u32) -> Way) -> Vec<Way> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    there(&gpu.device);
    let ways = generate::texture(&gpu.device, &described(SIZE, WAYS, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let bytes = u64::from(PITCH * SIZE[1]);
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE);
    let mut rows = vec![0u8; bytes as usize];
    let place = |x: u32, y: u32| (PITCH * y + 4 * x) as usize;
    for (x, y) in points() {
        for (i, v) in went(x, y).into_iter().enumerate() {
            assert_eq!(whole(half(v)), v, "a number that does not fit");
            rows[place(x, y) + 2 * i..][..2].copy_from_slice(&half(v).to_le_bytes());
        }
    }
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&ways, &buffer, WAYS, SIZE, PITCH, true);
    // (A copy leaves a texture where a copy writes.) SAFETY: an open list, a texture that is there.
    gpu.run(|list| unsafe { super::super::fsr::generated::old(list, &[&ways], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
    let mut got = None;
    gpu.run(|list| got = record(&gpu.device, list, (&ways, WAYS), SCALE, PICTURE));
    let back = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes, D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(&got.expect("nothing was made"), &back, WAYS, SIZE, PITCH, false);
    let rows = gpu.read_buffer(&back, 0, bytes);
    let number = |at: usize| whole(u16::from_le_bytes([rows[at], rows[at + 1]]));
    points().map(|(x, y)| [number(place(x, y)), number(place(x, y) + 2)]).collect()
}

/// The points of the picture that came out otherwise than they should.
fn wrong(got: &[Way], wanted: &dyn Fn(u32, u32) -> Way) -> Vec<(u32, u32, Way)> {
    points().zip(got).filter(|((x, y), got)| **got != wanted(*x, *y)).map(|((x, y), got)| (x, y, *got)).collect()
}

/// A drop goes as what is around it does, with the camera at rest and turning, whether it fell far or not, short or long. What is large keeps its way, and so
/// do what stands still in the picture, as an aerial of one's own car, and what is outside of it.
#[test]
fn a_drop_goes_as_what_is_around_it() {
    let Some(gpu) = Gpu::get() else { return };
    for behind in [[0.0, 0.0], [10.0, -4.0]] {
        // Lone points, one at the picture's edge and one in its corner, where most of what would be around them is outside; a streak two wide and nine
        // high, and one three wide and long: they fell along themselves.
        let lone = |x: u32, y: u32| matches!((x, y), (6, 6) | (12, 9) | (0, 20) | (0, 0));
        let streak = |x: u32, y: u32| (20..22).contains(&x) && (4..13).contains(&y) || (60..63).contains(&x) && (20..52).contains(&y);
        // One that fell five points, and one that went a point and a half: that makes no cross.
        let (slow, still) = ((8, 30), (16, 30));
        // A leaf, twice as wide as the way to the ring.
        let leaf = |x: u32, y: u32| (36..46).contains(&x) && (24..36).contains(&y);
        // Three quarters of a point a frame.
        let aerial = |x: u32, y: u32| (90..92).contains(&x) && (30..44).contains(&y);
        // (Outside of the picture the same drops again.)
        let outside = |x: u32, y: u32| x >= PICTURE[0] || y >= PICTURE[1];
        let went = |x: u32, y: u32| match () {
            _ if outside(x, y) => if (x + y) % 7 == 0 { [0.0, -400.0] } else { [2.0, 2.0] },
            _ if lone(x, y) || streak(x, y) => [6.0, -400.0],
            _ if leaf(x, y) => [50.0, 60.0],
            _ if aerial(x, y) => [1.5, 0.0],
            _ if (x, y) == slow => [behind[0], behind[1] + 20.0],
            _ if (x, y) == still => [behind[0] + 3.0, behind[1]],
            _ => behind,
        };
        let wanted = |x: u32, y: u32| if !outside(x, y) && (lone(x, y) || streak(x, y) || (x, y) == slow) { behind } else { went(x, y) };
        assert_eq!(wrong(&through(&gpu, &went), &wanted), [], "behind them {behind:?}");
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// Most of what is around it counts, wherever the others are, and nothing that is outside of the picture.
#[test]
fn a_drop_goes_as_most_of_what_is_around_it() {
    let Some(gpu) = Gpu::get() else { return };
    // Two that fell side by side: each is the last, or one of the first, of those around the other. One in the corner, where ten of the sixteen are outside,
    // and two of the six that are not go another way, a point far.
    let went = |x: u32, y: u32| match (x, y) {
        (30, 60) | (0, 0) => [6.0, -400.0],
        (35, 65) => [50.0, 60.0],
        (5, 0) | (0, 5) => [2.0, 0.0],
        _ => [10.0, -4.0],
    };
    let wanted = |x: u32, y: u32| if [(30, 60), (0, 0), (35, 65)].contains(&(x, y)) { [10.0, -4.0] } else { went(x, y) };
    assert_eq!(wrong(&through(&gpu, &went), &wanted), []);
    // The six go three ways, and what goes nowhere would be in the middle of them all: but there is no such point.
    let went = |x: u32, y: u32| match (x, y) {
        (0, 0) => [6.0, -400.0],
        (2, 0) | (0, 2) => [2.0, 0.0],
        (2, 2) | (5, 0) => [-1.0, 3.5],
        (0, 5) | (5, 5) => [-1.0, -3.5],
        _ => [0.0, 0.0],
    };
    let wanted = |x: u32, y: u32| if (x, y) == (0, 0) { [2.0, 0.0] } else { went(x, y) };
    assert_eq!(wrong(&through(&gpu, &went), &wanted), []);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

/// A cable keeps its way however it lies, thin or less so, to the picture's edge, and also where it goes along itself, as a long drop does.
#[test]
fn a_cable_keeps_its_way_however_it_lies() {
    let Some(gpu) = Gpu::get() else { return };
    for degrees in [0.0f32, 4.0, 10.0, 20.0, 35.0, 42.0, 45.0, 50.0, 60.0, 75.0, 90.0, 110.0, 135.0, 165.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let off = |x: u32, y: u32| ((x as f32 - 57.3) * -sin + (y as f32 - 41.2) * cos).abs();
        // (The way of the second and the third is that of the cable at 45 degrees.)
        for (thick, way) in [(1.5, [-12.0, 8.0]), (1.0, [16.0, 32.0]), (1.5, [16.0, 32.0]), (3.0, [-12.0, 8.0])] {
            let went = |x: u32, y: u32| if off(x, y) <= thick / 2.0 { way } else { [0.0, 0.0] };
            assert_eq!(wrong(&through(&gpu, &went), &went), [], "at {degrees} degrees, {thick} thick, {way:?}");
        }
    }
}

/// One that turns a little goes nowhere quite as it does a few points further. It keeps its way too: two ways are the same to half a point.
#[test]
fn a_cable_that_turns_a_little_keeps_its_way() {
    let Some(gpu) = Gpu::get() else { return };
    for degrees in [0.0f32, 20.0, 42.0, 60.0, 90.0, 135.0, 165.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let steep = sin.abs() > cos.abs();
        let went = |x: u32, y: u32| {
            if ((x as f32 - 57.3) * -sin + (y as f32 - 41.2) * cos).abs() > 0.75 {
                return [0.0, 0.0];
            }
            // From two points and a half to four and a half and back, a tenth more with each point along it, across it.
            let along = if steep { y } else { x };
            let far = 10.0 + 0.375 * ((along % 40) as f32 - 20.0).abs();
            if steep { [far / 2.0, 0.0] } else { [0.0, far] }
        };
        assert_eq!(wrong(&through(&gpu, &went), &went), [], "at {degrees} degrees");
    }
}

/// Only what makes crosses of them gets ours: not Ray Reconstruction, not another model, and not ways kept at the output's size, which the rule is not for.
#[test]
fn only_a_model_that_makes_crosses_gets_ours() {
    assert!(wanted(false, false, true));
    let others = [(true, false, true), (false, true, true), (false, false, false)];
    assert_eq!(others.map(|(rays, at_output, crosses)| wanted(rays, at_output, crosses)), [false; 3]);
}

/// There is nothing to do while it is dry, but for the last drops; not known counts as rain.
#[test]
fn dry_weather_has_no_drops() {
    let ago = |seconds: f32| Some(Duration::from_secs_f32(seconds));
    assert!(may_be_there(Some(true), None) && may_be_there(None, None) && may_be_there(Some(false), ago(1.0)));
    assert!(!may_be_there(Some(false), None) && !may_be_there(Some(false), ago(4.0)));
}

/// A texture the card once does not make is tried again later, but not in every frame; a program that is really refused stays so.
#[test]
fn a_failed_texture_is_tried_again_later_but_not_at_once() {
    let mut all = All::default();
    let start = Instant::now();
    // The first try is at once, before any failure is remembered.
    assert!(all.texture_due(start));
    all.texture_failed(start, "a test failure");
    assert!(!all.texture_due(start), "not again at once");
    assert!(!all.texture_due(start + TEXTURE_AGAIN - Duration::from_millis(1)), "still within the pause");
    assert!(all.texture_due(start + TEXTURE_AGAIN), "after the pause, another try");
    // Each failed try starts the pause again from its own time.
    let later = start + TEXTURE_AGAIN;
    all.texture_failed(later, "again");
    assert!(!all.texture_due(later + TEXTURE_AGAIN - Duration::from_secs(1)));
    assert!(all.texture_due(later + TEXTURE_AGAIN));
    // A texture that is made clears the pause.
    all.texture_made();
    assert!(all.texture_due(later));
    // A texture failure does not change the program's state.
    let mut refused = All { program: Program::Refused, ..All::default() };
    refused.texture_failed(Instant::now(), "x");
    assert!(matches!(refused.program, Program::Refused), "a really refused program stays refused");
    let mut fresh = All::default();
    fresh.texture_failed(Instant::now(), "x");
    assert!(matches!(fresh.program, Program::NotAsked), "the program is not refused by a texture");
}

/// A texture made after a failure clears the pause, so a new drop gets a try at once instead of waiting out the old failure.
#[test]
fn a_texture_made_after_a_failure_clears_the_pause() {
    let mut all = All::default();
    let start = Instant::now();
    all.texture_failed(start, "a test failure");
    assert!(!all.texture_due(start + Duration::from_secs(1)), "still in the pause");
    all.texture_made();
    assert!(all.texture_due(start + Duration::from_secs(1)), "a success cleared the pause");
    // The next failure starts a fresh pause from its own time.
    let again = start + Duration::from_secs(2);
    all.texture_failed(again, "again");
    assert!(!all.texture_due(again + Duration::from_secs(1)));
    assert!(all.texture_due(again + TEXTURE_AGAIN));
}

/// The frame that asks for the program does not wait for it: DLSS gets the engine's own until it is there. It is asked for once.
#[test]
fn no_frame_waits_for_the_program() {
    let Some(gpu) = Gpu::get() else { return };
    let ways = generate::texture(&gpu.device, &described(SIZE, WAYS, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let as_it_was = |program: Program| super::super::dlss::held(&ALL).get_or_insert_default().program = program;
    for program in [Program::NotAsked, Program::Comes, Program::Refused] {
        as_it_was(program);
        gpu.run(|list| assert!(record(&gpu.device, list, (&ways, WAYS), SCALE, PICTURE).is_none()));
    }
    let mut all = All { program: Program::Refused, ..All::default() };
    soon(&gpu.device, &mut all);
    assert!(matches!(all.program, Program::Refused), "asked for again");
    // Asked for in dry weather too: the first drop finds it.
    as_it_was(Program::NotAsked);
    rains(&gpu.device, false);
    assert!(matches!(super::super::dlss::held(&ALL).as_ref().unwrap().program, Program::NotAsked), "nobody has such a model");
    rains(&gpu.device, true);
    assert!(!matches!(super::super::dlss::held(&ALL).as_ref().unwrap().program, Program::NotAsked));
    there(&gpu.device);
}

/// As if everything left before had been left long ago: whether it goes when upscalers' things are looked at. (Another test may be recording just now.)
fn what_is_left_goes() -> bool {
    LEFT.is_older(Duration::from_secs(60));
    let since = Instant::now();
    while !LEFT.is_empty() && since.elapsed() < Duration::from_secs(20) {
        super::super::dlss::sweep();
        std::thread::sleep(Duration::from_millis(5));
    }
    LEFT.is_empty()
}

/// The texture goes back when it is dry or the engine ends its upscaler, but not while lists on their way may use it.
#[test]
fn the_texture_goes_back_when_it_is_dry() {
    let Some(gpu) = Gpu::get() else { return };
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    assert!(what_is_left_goes());
    let ends: [&dyn Fn(); 2] = [&|| assert!(!rains(&gpu.device, false)), &leave];
    for ends in ends {
        let ours = Ours { texture: texture(&gpu.device, SIZE, WAYS).unwrap(), of: (SIZE, WAYS) };
        super::super::dlss::held(&ALL).get_or_insert_default().ours = Some(ours);
        ends();
        assert!(super::super::dlss::held(&ALL).as_ref().unwrap().ours.is_none());
        sweep();
        assert!(!LEFT.is_empty(), "the card may still use it");
        assert!(what_is_left_goes());
    }
}

/// Who chooses FSR or XeSS while it rains gets it back too: the engine ends one upscaler then, and begins with the next.
#[test]
fn it_goes_with_the_upscaler() {
    let dlss = include_str!("dlss.rs").replace('\r', "");
    let from = dlss.find("extern \"system\" fn destroy(").expect("where the engine ends it");
    let body = dlss[from..].split("\n}\n").next().unwrap();
    assert!(body.lines().any(|line| line.trim() == "drops::leave();"));
}

/// Another size gets another texture, and the one before stays until no list can use it.
#[test]
fn another_size_gets_another_texture() {
    let Some(gpu) = Gpu::get() else { return };
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    there(&gpu.device);
    leave();
    assert!(what_is_left_goes());
    let mut given = Vec::new();
    for (size, left) in [(SIZE, false), (SIZE, false), ([64, 40], true)] {
        let ways = generate::texture(&gpu.device, &described(size, WAYS, D3D12_RESOURCE_FLAG_NONE)).unwrap();
        gpu.run(|list| given.push(record(&gpu.device, list, (&ways, WAYS), SCALE, [60, 40]).unwrap()));
        assert_eq!(!LEFT.is_empty(), left);
    }
    assert!(given[0] == given[1] && given[1] != given[2]);
}

/// DLSS gets ours, and nothing else does.
#[test]
fn it_is_for_dlss_alone() {
    let source = include_str!("dlss.rs");
    assert_eq!(source.matches("calm_ways").count(), 2);
    assert!(source.contains("drops::rains(&renderer.device, drops::wanted(found.is_some(), vectors_at_output, TAKEN_BY.contains(&model))) {"));
    assert!(source.contains("map.resource(c\"MotionVectors\", calm_ways.as_ref().unwrap_or(vectors_given).as_raw());"));
}

/// A texture the card does not make once is not the program refused until the next start: `record` notes the failure for a later, limited try instead. The
/// making needs a card, so the call site is read as text, as the upscaler wiring tests above read `dlss.rs`.
#[test]
fn a_failed_texture_does_not_refuse_the_program_for_good() {
    let source = include_str!("drops.rs").replace('\r', "");
    let record = source.split("pub(super) fn record(").nth(1).expect("record");
    let body = record.split("\n}\n").next().expect("record body");
    assert!(!body.contains(".refuse("), "a texture failure refuses the program until the next start");
    assert!(body.contains("texture_due"), "the next try is not held to a pause");
    assert!(body.contains("texture_failed"), "the failure is noted for the pause");
}
