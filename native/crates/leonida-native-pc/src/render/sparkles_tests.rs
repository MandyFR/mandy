//! What the upscaler gets, read back.
use super::super::generate::{self, plain as described};
use super::super::testgpu::{Gpu, committed};
use super::*;

const SIZE: [u32; 2] = [64, 32];
const PITCH: u32 = 512;

fn filled(gpu: &Gpu, format: DXGI_FORMAT, bytes: usize, texel: impl Fn(u32, u32) -> Vec<f32>) -> ID3D12Resource {
    let to = generate::texture(&gpu.device, &described(SIZE, format, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
    let mut rows = vec![0u8; (PITCH * SIZE[1]) as usize];
    for (x, y) in (0..SIZE[0]).flat_map(|x| (0..SIZE[1]).map(move |y| (x, y))) {
        let at = (PITCH * y) as usize + x as usize * bytes;
        let words: Vec<u8> = texel(x, y).iter().flat_map(|v| v.to_le_bytes()).collect();
        rows[at..at + bytes].copy_from_slice(&words);
    }
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(&to, &buffer, format, SIZE, PITCH, true);
    home(gpu, &to);
    to
}

/// (A copy leaves a texture where a copy writes.)
fn home(gpu: &Gpu, texture: &ID3D12Resource) {
    // SAFETY: an open list, a texture that is there.
    gpu.run(|list| unsafe { super::super::fsr::generated::old(list, &[texture], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
}

/// A point that is suddenly a hundred times as bright is brought down to what was around it, and stays so a few pictures long at the most; the rest of the
/// picture, and all of the first one, is the engine's to the bit. Off, nothing is made.
#[test]
fn a_point_that_flashes_is_brought_down_and_nothing_else() {
    let Some(gpu) = Gpu::get() else { return };
    crate::classic::host::is(&gpu.device);
    const COLOUR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
    // (Rows of 64 texels of 16 bytes are longer than a pitch of 512.)
    const WIDE: u32 = 1024;
    let grey = |x: u32, y: u32| 0.2 + 0.01 * ((x * 3 + y * 5) % 7) as f32;
    let picture = |flash: bool| {
        let to = generate::texture(&gpu.device, &described(SIZE, COLOUR, D3D12_RESOURCE_FLAG_NONE)).unwrap();
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(WIDE * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
        let bytes: Vec<u8> = (0..SIZE[1])
            .flat_map(|y| (0..SIZE[0]).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let v = if flash && (x, y) == (20, 10) { 30.0 } else { grey(x, y) };
                [v, v * 0.5, v * 0.25, 1.0]
            })
            .flat_map(f32::to_le_bytes)
            .collect();
        gpu.write_buffer(&buffer, 0, &bytes);
        gpu.copy_rows(&to, &buffer, COLOUR, SIZE, WIDE, true);
        home(&gpu, &to);
        to
    };
    let (still, flashes) = (picture(false), picture(true));
    let depth = filled(&gpu, DXGI_FORMAT_R32_FLOAT, 4, |_, _| vec![0.5]);
    let vectors = filled(&gpu, DXGI_FORMAT_R32G32_FLOAT, 8, |_, _| vec![0.0, 0.0]);
    let look = |colour: &ID3D12Resource| {
        let of = Picture { colour: (colour, COLOUR), depth: &depth, vectors: &vectors, render: SIZE, vectors_scale: [1.0; 2], vectors_at_output: false, inverted: true, reset: false, pre_exposure: 1.0 };
        let mut got = None;
        gpu.run(|list| got = record(&gpu.device, list, &of));
        got.map(|got| {
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(WIDE * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
            gpu.copy_rows(&got, &buffer, COLOUR, SIZE, WIDE, false);
            let bytes = gpu.read_buffer(&buffer, 0, u64::from(WIDE * SIZE[1]));
            bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<f32>>()
        })
    };
    let own = |flash: bool| -> Vec<f32> {
        (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))).flat_map(|(x, y)| if flash && (x, y) == (20, 10) { [30.0, 15.0, 7.5, 1.0] } else { let v = grey(x, y); [v, v * 0.5, v * 0.25, 1.0] }).collect()
    };
    ask(None);
    assert!(look(&still).is_none() && ALL.lock().unwrap().is_none(), "off by itself, and nothing is made");
    ask(Some(true));
    for n in 0..5 {
        assert!(look(&still).unwrap() == own(false), "picture {n} has no such point");
    }
    let at = 4 * (10 * SIZE[0] + 20) as usize;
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
    assert!(ALL.lock().unwrap().as_ref().is_some_and(|all| all.kept.is_none() && !all.left.is_empty()));
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}
