//! MVFG, the usual engine's own frame generation ([`crate::classic::mvfg`]), as [`super::screen`] uses it: a third generator beside NVIDIA's and AMD's,
//! which needs nobody's library and makes up to five pictures to a frame on any card, from how the engine's points moved and how far away they are.
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

pub(super) use crate::classic::mvfg::Context;
use crate::classic::mvfg::Frame;

use super::fsr::generated::old;
use super::generate::Inputs;

/// Records the pictures between the frame before and this one, at even steps. After `reset` they are this one. `matches`: where the two frames
/// contradict what the engine says moved, the motion of something close by under which they agree.
///
/// # Safety
/// An open list; the textures are at home, where they are left, and live, as does `context`, until it has run.
pub(super) unsafe fn record(
    list: &ID3D12GraphicsCommandList7,
    context: &Context,
    (picture, size, format): (&ID3D12Resource, [u32; 2], DXGI_FORMAT),
    into: &[ID3D12Resource],
    inputs: &Inputs,
    reset: bool,
    matches: bool,
) -> Result<(), String> {
    let (said, copies) = (&inputs.said, &inputs.copies);
    // (Its barriers are of the older kind, as those of AMD's library.)
    let (home, read, written) = (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    let reads = [picture, &copies.depth, &copies.vectors];
    let writes: Vec<_> = into.iter().collect();
    let frame = Frame {
        depth: &copies.depth,
        vectors: &copies.vectors,
        picture,
        outputs: into,
        size,
        format,
        render: said.vectors_size,
        depth_size: said.render,
        vectors_scale: said.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v }),
        planes: said.planes,
        depth_inverted: said.inverted,
        reset,
        matches,
    };
    // SAFETY: the caller's.
    unsafe {
        old(list, &reads, home, read);
        old(list, &writes, home, written);
        let done = context.generate(list, &frame);
        old(list, &writes, written, home);
        old(list, &reads, read, home);
        done
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use windows::Win32::Graphics::Dxgi::Common::*;

    use super::super::generate::{self, Copies, Said, plain};
    use super::super::testgpu::{Gpu, committed};
    use super::*;

    /// What moved is in its place on the way in each picture between two, and what stood still is as it was.
    #[test]
    fn what_moves_is_on_its_way_in_each_picture_between() {
        let Some(gpu) = Gpu::get() else { return };
        crate::classic::host::is(&gpu.device);
        const SIZE: [u32; 2] = [1280, 720];
        const PITCH: u32 = SIZE[0] * 4;
        const BYTES: u64 = PITCH as u64 * SIZE[1] as u64;
        let format = DXGI_FORMAT_R10G10B10A2_UNORM;
        let texture = |format, flags| generate::texture(&gpu.device, &plain(SIZE, format, flags)).unwrap();
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_FLAG_NONE);
        let filled = |t: &ID3D12Resource, format, value: &dyn Fn(u32, u32) -> u32| {
            let rows: Vec<u8> = (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (x, y))).flat_map(|(x, y)| value(x, y).to_le_bytes()).collect();
            gpu.write_buffer(&buffer, 0, &rows);
            gpu.copy_rows(t, &buffer, format, SIZE, PITCH, true);
            // (That copy leaves it where a copy writes.)
            // SAFETY: an open list, a texture that is there.
            gpu.run(|list| unsafe { old(list, &[t], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
        };
        let copies = Arc::new(Copies::for_tests(texture(DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_NONE), texture(DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE)));
        let picture = texture(format, D3D12_RESOURCE_FLAG_NONE);
        let into: Vec<_> = (0..3).map(|_| texture(format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)).collect();
        // A light square of 160 before something dark, nearer than that; it goes 32 to the right with every frame.
        const STEP: u32 = 32;
        const DARK: u32 = 100 | 100 << 10 | 100 << 20 | 3 << 30;
        let inside = |x: u32, y: u32, left: u32| (left..left + 160).contains(&x) && (280..440).contains(&y);
        let said = Said { render: SIZE, vectors_size: SIZE, ..generate::tests::SAID_LARGE };
        let made = Context::make(SIZE, format, SIZE).unwrap();
        let mut left = 400;
        let mut firsts = Vec::new();
        for n in 0..4 {
            left += STEP;
            filled(&copies.depth, DXGI_FORMAT_R32_FLOAT, &|x, y| if inside(x, y, left) { 0.05f32 } else { 0.001 }.to_bits());
            // (To where it was: -32 as half a float.)
            filled(&copies.vectors, DXGI_FORMAT_R16G16_FLOAT, &|x, y| if inside(x, y, left) { 0xD000 } else { 0 });
            filled(&picture, format, &|x, y| if inside(x, y, left) { 900 | 900 << 10 | 900 << 20 | 3 << 30 } else { DARK });
            let inputs = Inputs { copies: copies.clone(), said, view: None, consumed: Default::default() };
            let mut done = Ok(());
            // SAFETY: an open list; everything lives until it has run.
            gpu.run(|list| done = unsafe { record(list, &made, (&picture, SIZE, format), &into, &inputs, n == 0, false) });
            done.unwrap();
            if n == 0 {
                gpu.copy_rows(&into[0], &buffer, format, SIZE, PITCH, false);
                firsts = gpu.read_buffer(&buffer, u64::from(PITCH) * 360, PITCH.into());
            }
        }
        let light = |row: &[u8]| {
            let at: Vec<usize> = row.chunks_exact(4).enumerate().filter(|(_, t)| u32::from_le_bytes([t[0], t[1], t[2], t[3]]) & 1023 > 500).map(|(x, _)| x).collect();
            (at[0], at[at.len() - 1])
        };
        assert_eq!(light(&firsts), (432, 591), "nothing came before the first: it is that one");
        for (k, into) in into.iter().enumerate() {
            gpu.copy_rows(into, &buffer, format, SIZE, PITCH, false);
            let row = gpu.read_buffer(&buffer, u64::from(PITCH) * 360, PITCH.into());
            let (from, to) = light(&row);
            let there = (left - STEP) as usize + (STEP as usize * (k + 1)) / 4;
            assert!(from.abs_diff(there) <= 2 && to.abs_diff(there + 159) <= 2, "picture {k}: {from} to {to}, not {there} to {}", there + 159);
            let still = gpu.read_buffer(&buffer, u64::from(PITCH) * 100, PITCH.into());
            assert!(still.chunks_exact(4).all(|t| u32::from_le_bytes([t[0], t[1], t[2], t[3]]) & 0x3fff_ffff == DARK & 0x3fff_ffff), "picture {k}: what stands still");
        }
        let complaints = gpu.complaints();
        assert!(complaints.is_empty(), "{}", complaints.join(" | "));
    }

    /// A whole number as half a float.
    fn half(v: i32) -> u32 {
        if v == 0 {
            return 0;
        }
        let high = v.unsigned_abs().ilog2();
        u32::from(v < 0) << 15 | (15 + high) << 10 | (v.unsigned_abs() << 10 >> high & 1023)
    }

    /// The picture halfway between the last two of three frames, along one row. `at(n, x, y)`: what frame `n` shows there (0 to 1023), how near it is
    /// (1 at the eye), and how far to the right it went since the frame before.
    fn halfway(gpu: &Gpu, at: &dyn Fn(i32, i32, i32) -> (u32, f32, i32), row: u32, matches: bool) -> Vec<u32> {
        const SIZE: [u32; 2] = [1280, 720];
        const PITCH: u32 = SIZE[0] * 4;
        crate::classic::host::is(&gpu.device);
        let format = DXGI_FORMAT_R10G10B10A2_UNORM;
        let texture = |format, flags| generate::texture(&gpu.device, &plain(SIZE, format, flags)).unwrap();
        let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
        let copies = Arc::new(Copies::for_tests(texture(DXGI_FORMAT_R32_FLOAT, D3D12_RESOURCE_FLAG_NONE), texture(DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE)));
        let (picture, into) = (texture(format, D3D12_RESOURCE_FLAG_NONE), [texture(format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)]);
        let context = Context::make(SIZE, format, SIZE).unwrap();
        let said = Said { render: SIZE, vectors_size: SIZE, ..generate::tests::SAID_LARGE };
        for n in 0..3 {
            let all: Vec<_> = (0..SIZE[1] as i32).flat_map(|y| (0..SIZE[0] as i32).map(move |x| (x, y))).map(|(x, y)| at(n, x, y)).collect();
            let fill = |t: &ID3D12Resource, format, value: &dyn Fn(&(u32, f32, i32)) -> u32| {
                gpu.write_buffer(&buffer, 0, &all.iter().flat_map(|v| value(v).to_le_bytes()).collect::<Vec<_>>());
                gpu.copy_rows(t, &buffer, format, SIZE, PITCH, true);
                // SAFETY: an open list, a texture that is there.
                gpu.run(|list| unsafe { old(list, &[t], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
            };
            fill(&picture, format, &|v| v.0 | v.0 << 10 | v.0 << 20 | 3 << 30);
            fill(&copies.depth, DXGI_FORMAT_R32_FLOAT, &|v| v.1.to_bits());
            fill(&copies.vectors, DXGI_FORMAT_R16G16_FLOAT, &|v| half(-v.2));
            let inputs = Inputs { copies: copies.clone(), said, view: None, consumed: Default::default() };
            let mut done = Ok(());
            // SAFETY: an open list; everything lives until it has run.
            gpu.run(|list| done = unsafe { record(list, &context, (&picture, SIZE, format), &into, &inputs, n == 0, matches) });
            done.unwrap();
        }
        gpu.copy_rows(&into[0], &buffer, format, SIZE, PITCH, false);
        gpu.read_buffer(&buffer, u64::from(PITCH * row), PITCH.into()).chunks_exact(4).map(|t| u32::from_le_bytes([t[0], t[1], t[2], t[3]]) & 1023).collect()
    }

    /// The engine says how the ground moves, and nothing of the shadow on it: one that goes with who throws it was shown twice, half as dark.
    #[test]
    fn a_shadow_goes_with_who_throws_it_and_is_there_once() {
        let Some(gpu) = Gpu::get() else { return };
        // The ground goes 8 to the right with every frame, who walks there 40, and the shadow at their feet as far; one that hangs on the camera
        // (a car's, seen from behind it) stays where it is.
        for (step, name) in [(40, "a walker's"), (0, "a car's")] {
            let at = |n: i32, x: i32, y: i32| {
                let left = 500 + n * step;
                let ground = 640 + (x - n * 8).rem_euclid(16) as u32;
                match (x - left, y) {
                    (0..80, 200..300) => (300, 0.05, step),
                    (0..160, 300..380) => (ground / 3, 0.01, 8),
                    _ => (ground, 0.01, 8),
                }
            };
            let row = halfway(&gpu, &at, 340, true);
            let left = 500 + step * 3 / 2;
            let wrong: Vec<_> = (300..900).filter(|x| (row[*x as usize] < 430) != (left..left + 160).contains(x)).collect();
            assert!(wrong.len() <= 12, "{name}: {} texels are lit or dark that should not be: {wrong:?}", wrong.len());
            // (What it goes by are texels three to each side: an edge is soft over some seven. It was a half shadow of 32.)
            let half = (300..900).filter(|x| (280..580).contains(&row[*x as usize])).count();
            assert!(half <= 16, "{name}: {half} texels are neither");
        }
        let complaints = gpu.complaints();
        assert!(complaints.is_empty(), "{}", complaints.join(" | "));
    }
}
