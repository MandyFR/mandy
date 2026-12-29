use super::*;
use crate::rr::software::warp;

pub(super) fn frame(index: u64, yaw: f32) -> Frame {
    let (sin, cos) = yaw.sin_cos();
    let mut clip = [[0.0; 4]; 4];
    (clip[0][0], clip[1][1], clip[2][2], clip[2][3], clip[3][2]) = (1.0, 1.7, 0.1 / 4999.9, -1.0, 500.0 / 4999.9);
    let view = [[cos, 0.0, sin, 0.0], [0.0, 1.0, 0.0, 0.0], [-sin, 0.0, cos, 0.0], [0.0, 0.0, 0.0, 1.0]];
    Frame {
        matrices: [view, clip],
        position: [0.0; 3],
        axes: [[0.0, 1.0, 0.0], [sin, 0.0, cos]],
        bounds: [0.1, 5000.0],
        jitter: [0.0; 2],
        index,
        serial: index as u32,
        size: [16, 8],
    }
}

#[test]
fn only_a_radeon_rx_9000_on_windows_11_may_have_it() {
    let card = |vendor, device| crate::radeon::of_ids(vendor, device);
    for id in [0x7550, 0x7551, 0x7590] {
        assert_eq!(fits(card(0x1002, id), true, Some(true)), Ok(()), "{id:#x}");
    }
    // RX 7900, RX 6800, a Strix Halo, an unknown Radeon; the same number of another maker; no card.
    for of in [card(0x1002, 0x744C), card(0x1002, 0x73BF), card(0x1002, 0x1586), card(0x1002, 0x9999), card(0x10DE, 0x7550), card(0x8086, 0xE20B), None] {
        assert!(fits(of, true, Some(true)).is_err(), "{of:?}");
    }
    assert!(fits(card(0x1002, 0x7550), false, Some(true)).is_err());
    assert!(fits(card(0x1002, 0x7550), true, Some(false)).is_err());
    assert!(fits(card(0x1002, 0x7550), true, None).is_err());
}

#[test]
fn a_fast_turn_keeps_the_history_and_a_cut_a_jump_or_another_size_drops_it() {
    let before = frame(10, 0.0);
    assert!(frame(11, 0.3).follows(&before));
    assert!(frame(12, 0.0).follows(&before), "a generated picture between");
    assert!(!frame(13, 0.0).follows(&before));
    assert!(!frame(9, 0.0).follows(&before));
    assert!(!frame(11, 0.4).follows(&before), "a cut");
    assert!(!Frame { position: [6.0, 0.0, 0.0], ..frame(11, 0.0) }.follows(&before));
    assert!(!Frame { size: [16, 9], ..frame(11, 0.0) }.follows(&before));
    assert!(!Frame { bounds: [0.1, 6000.0], ..frame(11, 0.0) }.follows(&before));
}

#[test]
fn only_the_dispatch_the_passes_are_for_is_taken() {
    let formats_of = |colour, depth, vectors| formats([(colour, [16, 8]), (depth, [16, 8]), (vectors, [16, 8])], [16, 8]);
    assert_eq!(
        formats_of(DXGI_FORMAT_R16G16B16A16_TYPELESS, DXGI_FORMAT_R32G8X24_TYPELESS, DXGI_FORMAT_R16G16_FLOAT),
        Ok([DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS, DXGI_FORMAT_R16G16_FLOAT])
    );
    assert!(formats_of(DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R16G16_FLOAT).is_err());
    assert!(formats_of(DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16_FLOAT).is_err());
    assert!(formats([(DXGI_FORMAT_R16G16B16A16_FLOAT, [15, 8]); 3], [16, 8]).is_err());
}

/// What the pass before the denoiser writes, on the software adapter: a wall 10 m away, seen the same in the frame before.
#[test]
fn the_picture_is_taken_apart_as_amd_s_header_asks() {
    let Some(mut gpu) = warp() else { return };
    let size = [16, 8];
    let pass = pass::split(&gpu.device).unwrap();
    let now = frame(1, 0.0);
    let (a, b) = (now.matrices[1][2][2], now.matrices[1][3][2]);
    let depth = -b / -10.0 - a;
    let texels = |of: &dyn Fn(usize) -> Vec<u8>| (0..128).flat_map(of).collect::<Vec<u8>>();
    let floats = |v: [f32; 4]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let rgba = DXGI_FORMAT_R32G32B32A32_FLOAT;
    // The last row is sky; its depth is 0.
    let sky = |i: usize| i >= 112;
    // A normal that looks down and away has both signs and the folded half.
    let n = [0.48, -0.6, -0.64];
    let hdr = gpu.input(size, rgba, 16, &texels(&|_| floats([2.0, 1.0, 0.5, 1.0])));
    let z = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &texels(&|i| if sky(i) { 0f32 } else { depth }.to_le_bytes().to_vec()));
    let v = gpu.input(size, DXGI_FORMAT_R32G32_FLOAT, 8, &texels(&|_| [2f32, -1.0].iter().flat_map(|f| f.to_le_bytes()).collect()));
    let d = gpu.input(size, rgba, 16, &texels(&|_| floats([0.5, 0.25, 0.0, 1.0])));
    let s = gpu.input(size, rgba, 16, &texels(&|_| floats([0.25; 4])));
    let nr = gpu.input(size, rgba, 16, &texels(&|i| floats([n[0], n[1], n[2], if i % 2 == 0 { 0.1 } else { 0.5 }])));
    let old = gpu.input(size, DXGI_FORMAT_R32_FLOAT, 4, &texels(&|_| (-10.125f32).to_le_bytes().to_vec()));
    let target = gpu.input(size, DXGI_FORMAT_R8G8B8A8_UNORM, 4, &texels(&|i| vec![0, 0, 0, if i % 4 == 3 { 21 | 32 } else { 3 }]));
    let inputs = [
        (Some(&hdr), rgba),
        (Some(&z), DXGI_FORMAT_R32_FLOAT),
        (Some(&v), DXGI_FORMAT_R32G32_FLOAT),
        (Some(&d), rgba),
        (Some(&s), rgba),
        (Some(&nr), rgba),
        (Some(&old), DXGI_FORMAT_R32_FLOAT),
        (Some(&target), DXGI_FORMAT_R8G8B8A8_UNORM),
    ];
    let half = DXGI_FORMAT_R16G16B16A16_FLOAT;
    let out = gpu.dispatch(&pass, &pass::split_words(&now, Some(&frame(0, 0.0))), size, &inputs, &[DXGI_FORMAT_R16_FLOAT, half, half, half, half]);
    let near = |got: [f32; 4], want: [f32; 4]| assert!((0..4).all(|i| (got[i] - want[i]).abs() < 0.004), "{got:?} {want:?}");
    let at = 3 * 16 + 5;
    // Signed: the camera looks down its negative axis. The motion in shares of the picture, and the depth before less now.
    assert!((out[0][at][0] + 10.0).abs() < 0.01, "{:?}", out[0][at]);
    near(out[1][at], [2.0 / 16.0, -1.0 / 8.0, -0.125, 1.0]);
    // The light: the picture over the squares of the surface's two colours, times each colour.
    let (d, s, c) = ([0.5, 0.25, 0.0], [0.25; 3], [2.0, 1.0, 0.5]);
    let light: [f32; 3] = std::array::from_fn(|i| c[i] / f32::max(d[i] * d[i] + s[i] * s[i], 0.0025));
    near(out[2][at], [d[0] * light[0], d[1] * light[1], d[2] * light[2], 0.0]);
    near(out[3][at], [s[0] * light[0], s[1] * light[1], s[2] * light[2], 0.0]);
    // Put together again it is the picture.
    let whole: [f32; 3] = std::array::from_fn(|i| d[i] * out[2][at][i] + s[i] * out[3][at][i]);
    assert!((0..3).all(|i| (whole[i] - c[i]).abs() < 0.01), "{whole:?}");
    // The normal unpacks, by AMD's own way, to what it was; then the roughness, and the kind of surface.
    let back = |u: f32, v: f32| {
        let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
        let z = 1.0 - x.abs() - y.abs();
        let t = (-z).clamp(0.0, 1.0);
        let m = [x - x.signum() * t, y - y.signum() * t, z];
        let l = m.iter().map(|c| c * c).sum::<f32>().sqrt();
        m.map(|c| c / l)
    };
    for (i, material) in [(at + 1, 2.0 / 3.0), (at, 0.0), (at + 2, 1.0 / 3.0)] {
        let [u, v, rough, kind] = out[4][i];
        let m = back(u, v);
        assert!((0..3).all(|k| (m[k] - n[k]).abs() < 0.01), "{m:?}");
        assert!((rough - if i % 2 == 0 { 0.1 } else { 0.5 }).abs() < 0.001 && (kind - material).abs() < 0.001, "{i}: {rough} {kind}");
    }
    // The sky has no depth (the denoiser lets it through), no light and no history.
    assert_eq!((out[0][115][0], out[1][115], out[2][115], out[3][115]), (0.0, [0.0; 4], [0.0; 4], [0.0; 4]));
}

/// What comes back: nothing where the denoiser changed nothing, or an edge, and a lone speck brought near its neighbours.
#[test]
fn only_a_speck_on_an_even_surface_is_changed() {
    let Some(mut gpu) = warp() else { return };
    let size = [16, 8];
    let pass = pass::compose(&gpu.device).unwrap();
    let rgba = DXGI_FORMAT_R32G32B32A32_FLOAT;
    // Two dark specks; the second stands beside another depth. And a bright pixel that the denoiser left alone.
    let (speck, at_an_edge, left_alone) = (3 * 16 + 4, 3 * 16 + 9, 5 * 16 + 4);
    let value = |i: usize| if i == speck || i == at_an_edge { 0.8 } else if i == left_alone { 1.2 } else { 1.0 };
    let fill = |gpu: &mut crate::rr::software::Gpu, of: &dyn Fn(usize) -> [f32; 4]| {
        gpu.input(size, rgba, 16, &(0..128).flat_map(|i| of(i).into_iter().flat_map(f32::to_le_bytes)).collect::<Vec<u8>>())
    };
    let hdr = fill(&mut gpu, &|i| [value(i), value(i), value(i), 0.5]);
    let half = fill(&mut gpu, &|_| [0.5; 4]);
    let normal = fill(&mut gpu, &|_| [0.5, 0.5, 0.5, 0.0]);
    let depth = fill(&mut gpu, &|i| [if i == at_an_edge + 1 { -20.0 } else { -10.0 }, 0.0, 0.0, 0.0]);
    let still = fill(&mut gpu, &|_| [0.0, 0.0, 0.0, 1.0]);
    let raw = fill(&mut gpu, &|i| [value(i); 4]);
    let clean = fill(&mut gpu, &|i| [if i == left_alone { 1.2 } else { 1.0 }; 4]);
    let inputs = [&hdr, &half, &half, &normal, &depth, &still, &raw, &raw, &clean, &clean].map(|t| (Some(t), rgba));
    let out = &gpu.dispatch(&pass, &size, size, &inputs, &[DXGI_FORMAT_R16G16B16A16_FLOAT])[0];
    // Two thirds of the way to its neighbours, by the bound (0.65 of 0.2).
    assert!((out[speck][0] - 0.93).abs() < 0.002, "{:?}", out[speck]);
    for i in (0..128).filter(|&i| i != speck) {
        assert!((out[i][0] - value(i)).abs() < 0.001 && out[i][3] == 0.5, "{i}: {:?}", out[i]);
    }
}

/// Off, or on any card but those: nothing is watched and no stage is made.
#[test]
fn nothing_is_there_without_it() {
    assert!(!watching());
    let mut slot = Some(Stage::default());
    assert!(Stage::of(&mut slot).is_none() && slot.is_none());
    assert_eq!(status(), "");
}
