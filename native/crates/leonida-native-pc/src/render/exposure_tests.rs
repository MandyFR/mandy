//! What the library gets, read back.
use super::super::generate::{self, plain as described};
use super::super::testgpu::{Gpu, committed};
use super::*;

const SIZE: [u32; 2] = [64, 32];
const PITCH: u32 = 1024;
const COLOUR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;

fn picture(gpu: &Gpu, light: impl Fn(u32, u32) -> f32) -> ID3D12Resource {
    let to = generate::texture(&gpu.device, &described(SIZE, COLOUR, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let from = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
    let texels = (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y)));
    let bytes: Vec<u8> = texels.flat_map(|(x, y)| [light(x, y); 4]).flat_map(f32::to_le_bytes).collect();
    gpu.write_buffer(&from, 0, &bytes);
    gpu.copy_rows(&to, &from, COLOUR, SIZE, PITCH, true);
    // SAFETY: an open list, a texture that is there. (A copy leaves it where a copy writes.)
    gpu.run(|list| unsafe { super::super::fsr::generated::old(list, &[&to], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
    to
}

/// By day it is 1 and at night 8, a few lamps or texels that are no numbers change nothing of it, and in between it goes from one to the other gently, but
/// at once after a cut.
#[test]
fn a_night_is_taken_to_be_brighter_and_a_day_as_it_is() {
    let Some(gpu) = Gpu::get() else { return };
    *ALL.lock().unwrap() = All::default();
    let look = |of: &ID3D12Resource, before: f32, reset: bool| {
        let mut got = None;
        gpu.run(|list| got = record(&gpu.device, list, (of, COLOUR), SIZE, before, reset));
        let back = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_NONE);
        gpu.copy_rows(&got.expect("a texture"), &back, DXGI_FORMAT_R32_FLOAT, [1, 1], 256, false);
        f32::from_le_bytes(gpu.read_buffer(&back, 0, 4).try_into().unwrap())
    };
    let is = |got: f32, want: f32| assert!((got - want).abs() < 0.01, "{got}, not {want}");
    let (day, night) = (picture(&gpu, |_, _| 0.5), picture(&gpu, |x, y| if (x, y) == (20, 10) { f32::NAN } else if x == 40 && y < 4 { 50.0 } else { 0.002 }));
    let dusk = picture(&gpu, |_, _| ((LIGHTS[0] + LIGHTS[1]) / 2.0).exp2());
    is(look(&day, 1.0, true), 1.0);
    is(look(&night, 1.0, true), 8.0);
    is(look(&dusk, 1.0, true), 8f32.sqrt());
    // What the engine multiplied the picture by is taken out again.
    is(look(&day, 256.0, true), 8.0);
    // From a night to a day without a cut: some of the way, further with every picture.
    is(look(&night, 1.0, true), 8.0);
    let way: Vec<f32> = (0..3).map(|_| look(&day, 1.0, false)).collect();
    assert!(way[0] < 8.0 && way.windows(2).all(|w| w[1] < w[0]) && way[2] >= 1.0, "{way:?}");
    is(look(&day, 1.0, true), 1.0);
    // And from a day to a night: into a tunnel not all at once.
    let way: Vec<f32> = (0..3).map(|_| look(&night, 1.0, false)).collect();
    assert!(way[0] < 8.0 && way.windows(2).all(|w| w[1] > w[0]), "{way:?}");
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

#[test]
fn it_follows_the_light_within_a_second() {
    assert!(weight(0.0) == 0.0 && weight(1.0 / 30.0) < 0.12 && weight(1.0) > 0.9);
}
