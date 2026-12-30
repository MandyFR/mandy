//! Broken points (not a number, or endless) taken out of the picture and of how things moved, before an upscaler gets them. It would spread one over those
//! around it and keep it: black or grey squares that stay for some frames.
//!
//! The rule and its program are the usual engine's (`crates/leonida-gpu`, upscaler_clean.rs, `shaders/clean.hlsl`), on by itself there too; this is only how
//! it is recorded here. The engine's textures are never written: the upscaler gets copies, in which every sound point is the engine's to the bit.
//! `LEONIDA_NATIVE_RENDER_CLEAN=0`: the engine's own.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::dlss::held;
use super::passes::{Is, Pass, Seen, texture, turn};

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clean.dxil"));
/// The card is through with everything recorded so long ago.
const GONE: Duration = Duration::from_secs(5);

/// A texture of ours, and what it was made for.
struct Copy {
    of: ([u32; 2], DXGI_FORMAT),
    ours: ID3D12Resource,
}

#[derive(Default)]
struct Kept {
    pass: Option<Pass>,
    /// The picture's and the movement's.
    copies: [Option<Copy>; 2],
    /// Those that lists on their way may still use.
    left: Vec<(Instant, Copy)>,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Kept {}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
static REFUSED: AtomicBool = AtomicBool::new(false);

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LEONIDA_NATIVE_RENDER_CLEAN").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false")))
}

/// Whether points of this format can be broken: only floats can.
fn can_break(format: DXGI_FORMAT) -> bool {
    matches!(
        format,
        DXGI_FORMAT_R11G11B10_FLOAT | DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R32G32B32A32_FLOAT | DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R32G32_FLOAT
    )
}

/// Records it into `list`, which is open: what the upscaler is to get in the place of the picture and of how things moved, both at home as the engine's are.
/// None: the engine's own. (`given`: none for one the upscaler does not get.)
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, given: [Option<Seen>; 2], render: [u32; 2]) -> [Option<ID3D12Resource>; 2] {
    if !on() || REFUSED.load(Relaxed) {
        return [None, None];
    }
    match held(&KEPT).get_or_insert_default().record(device, list, given, render) {
        Ok(ours) => ours,
        Err(why) => {
            tracing::warn!("PC renderer: broken points stay in what the upscaler gets until the next start: {why}");
            REFUSED.store(true, Relaxed);
            [None, None]
        }
    }
}

impl Kept {
    fn record(&mut self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, given: [Option<Seen>; 2], render: [u32; 2]) -> Result<[Option<ID3D12Resource>; 2], String> {
        self.left.retain(|(since, _)| since.elapsed() < GONE);
        if self.pass.is_none() {
            self.pass = Some(Pass::new(device, PROGRAM, 5, 1, 1)?);
        }
        let pass = self.pass.as_mut().ok_or("no program")?;
        let mut made = [None, None];
        for (n, given) in given.into_iter().enumerate() {
            let Some((theirs, format)) = given.filter(|given| can_break(given.1)) else { continue };
            // SAFETY: a plain question.
            let desc = unsafe { theirs.GetDesc() };
            let of = ([desc.Width as u32, desc.Height], format);
            if self.copies[n].as_ref().is_some_and(|copy| copy.of != of) {
                self.left.extend(self.copies[n].take().map(|copy| (Instant::now(), copy)));
            }
            if self.copies[n].is_none() {
                self.copies[n] = Some(Copy { of, ours: texture(device, of.0, format)? });
            }
            let Some(Copy { ours, .. }) = &self.copies[n] else { continue };
            turn(list, theirs, Is::Home, Is::Read);
            turn(list, ours, Is::Home, Is::Written);
            let words = [of.0[0], of.0[1], render[0], render[1], u32::from(n == 0)];
            pass.run(device, list, &words, &[Some((theirs, format))], &[(ours, format)], of.0.map(|s| s.div_ceil(8)));
            turn(list, ours, Is::Written, Is::Home);
            turn(list, theirs, Is::Read, Is::Home);
            made[n] = Some(ours.clone());
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::super::generate::{self, plain as described};
    use super::super::testgpu::{Gpu, committed};
    use super::*;

    const SIZE: [u32; 2] = [16, 16];
    const PITCH: u32 = 256;

    /// A broken point of the picture becomes the mean of those around it but for the brightest, one of the movement stands still, and all others are the
    /// engine's to the bit, one below nought too.
    #[test]
    fn broken_points_go_and_nothing_else() {
        let Some(gpu) = Gpu::get() else { return };
        let filled = |format: DXGI_FORMAT, texel: &dyn Fn(u32, u32) -> Vec<f32>| {
            let to = generate::texture(&gpu.device, &described(SIZE, format, D3D12_RESOURCE_FLAG_NONE)).unwrap();
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
            let mut rows = vec![0u8; (PITCH * SIZE[1]) as usize];
            for (x, y) in (0..SIZE[0]).flat_map(|x| (0..SIZE[1]).map(move |y| (x, y))) {
                let words: Vec<u8> = texel(x, y).iter().flat_map(|v| v.to_le_bytes()).collect();
                let at = (PITCH * y) as usize + x as usize * words.len();
                rows[at..at + words.len()].copy_from_slice(&words);
            }
            gpu.write_buffer(&buffer, 0, &rows);
            gpu.copy_rows(&to, &buffer, format, SIZE, PITCH, true);
            // (A copy leaves a texture where a copy writes.) SAFETY: an open list, a texture that is there.
            gpu.run(|list| unsafe { super::super::fsr::generated::old(list, &[&to], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON) });
            to
        };
        let read = |of: &ID3D12Resource, format: DXGI_FORMAT| -> Vec<f32> {
            let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH * SIZE[1]), D3D12_RESOURCE_FLAG_NONE);
            gpu.copy_rows(of, &buffer, format, SIZE, PITCH, false);
            gpu.read_buffer(&buffer, 0, u64::from(PITCH * SIZE[1])).chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
        };
        const COLOUR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
        const MOVES: DXGI_FORMAT = DXGI_FORMAT_R32G32_FLOAT;
        let of_picture = |x: u32, y: u32| match (x, y) {
            (5, 5) => vec![f32::NAN, 1.0, 1.0, 1.0],
            (6, 5) => vec![90.0, 90.0, 90.0, 1.0],
            (12, 3) => vec![-0.25, 0.5, f32::MIN_POSITIVE, 0.0],
            _ => vec![0.5, 0.25, 0.125, 1.0],
        };
        let of_moves = |x: u32, y: u32| if (x, y) == (9, 2) { vec![f32::INFINITY, 3.0] } else { vec![x as f32 - 4.0, y as f32 * 0.5] };
        let (picture, moves) = (filled(COLOUR, &of_picture), filled(MOVES, &of_moves));
        let mut got = [None, None];
        gpu.run(|list| got = record(&gpu.device, list, [Some((&picture, COLOUR)), Some((&moves, MOVES))], SIZE));
        let [Some(clean), Some(steady)] = &got else { panic!("nothing was made") };
        let (clean, steady) = (read(clean, COLOUR), read(steady, MOVES));
        for (x, y) in (0..SIZE[0]).flat_map(|x| (0..SIZE[1]).map(move |y| (x, y))) {
            let at = |n: u32| (PITCH / 4 * y + x * n) as usize;
            let wanted = if (x, y) == (5, 5) { vec![0.5, 0.25, 0.125, 1.0] } else { of_picture(x, y) };
            assert_eq!(clean[at(4)..at(4) + 4], wanted[..], "{x} {y}");
            let wanted = if (x, y) == (9, 2) { vec![0.0, 3.0] } else { of_moves(x, y) };
            assert_eq!(steady[at(2)..at(2) + 2], wanted[..], "{x} {y}");
        }
        // What can hold no such point is the engine's own.
        gpu.run(|list| got = record(&gpu.device, list, [Some((&picture, DXGI_FORMAT_R8G8B8A8_UNORM)), None], SIZE));
        assert!(got.iter().all(Option::is_none));
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }
}
