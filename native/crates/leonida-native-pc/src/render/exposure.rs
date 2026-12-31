//! How bright DLSS is to take the picture. NVIDIA's library can find that by itself, as the engine asks of its own upscaler. At night it then takes the picture
//! for so much brighter that model K keeps a surface's black samples instead of averaging them with its lit ones: dark specks on roads under headlights. A
//! number that is always the same is no better. 8 is right at night (at 1 whoever runs there leaves copies of themselves behind); by day 8 makes stairs of
//! cables and dark specks around cars, where 1 is better.
//!
//! And 1 is still too much for most of a day: a picture sixteen times as bright as white is all glare to model K, and what is thin and dark or moves over a
//! bright sky leaves dark specks in it (drops of rain, cables). So the number goes on below 1 as the light goes on above [`LIGHTS`]' day, twice the light
//! for half the number, which is about what the library finds for a day by itself.
//!
//! So it is found here: a small program looks at the light of the engine's picture (`shaders/exposure_by_day.hlsl`) and writes that number into a
//! texture of one texel, which the library gets in place of its own. It follows the light within a second or two, and at once after a cut.
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::passes::{Is, Pass, Seen, texture, turn};
use super::sheet::buffer;

const CODE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/exposure_by_day.dxil"));
/// The logarithms (base 2) of the light at which it is day, and night.
const LIGHTS: [f32; 2] = [-3.0, -7.0];
/// The largest number, a logarithm: 8.
const MOST: f32 = 3.0;
/// The smallest number, a logarithm: a picture a thousand times brighter than the first of day.
const LEAST: f32 = -10.0;
/// How long it takes to follow the light for the most part.
const FOLLOWS: f32 = 0.35;
/// Longer ago than this, what was there before says nothing any more.
const GAP: Duration = Duration::from_millis(250);
/// What the program says is read so many pictures later: the card is through with it.
const BACK: usize = 8;
const SAYS: Duration = Duration::from_secs(30);

struct Kept {
    pass: Pass,
    texel: ID3D12Resource,
    words: ID3D12Resource,
    back: ID3D12Resource,
    pictures: usize,
    last: Option<Instant>,
    said: Option<Instant>,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Kept {}

#[derive(Default)]
struct All {
    kept: Option<Kept>,
    refused: bool,
}

static ALL: Mutex<All> = Mutex::new(All { kept: None, refused: false });

/// It cannot be made in this run.
pub(super) fn refused() -> bool {
    ALL.lock().unwrap_or_else(|e| e.into_inner()).refused
}

/// How much of the new number is taken after so many seconds.
fn weight(seconds: f32) -> f32 {
    1.0 - (-seconds / FOLLOWS).exp()
}

/// `LEONIDA_NATIVE_DLSS_EXPOSURE_LIGHTS=<day>,<night>`: other lights than [`LIGHTS`], to find them.
fn lights() -> [f32; 2] {
    static READ: std::sync::OnceLock<[f32; 2]> = std::sync::OnceLock::new();
    *READ.get_or_init(|| {
        let said = std::env::var("LEONIDA_NATIVE_DLSS_EXPOSURE_LIGHTS").unwrap_or_default();
        let two: Vec<f32> = said.split(',').filter_map(|v| v.trim().parse().ok()).collect();
        match two[..] {
            [day, night] if day.is_finite() && night.is_finite() && day > night => [day, night],
            _ => LIGHTS,
        }
    })
}

/// `LEONIDA_NATIVE_DLSS_EXPOSURE_BY_DAY=0`: 1 for the whole of a day, as before 2.2.6.
fn least() -> f32 {
    #[cfg(test)]
    if let Some(least) = tests::LEAST_HERE.get() {
        return least;
    }
    static READ: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *READ.get_or_init(|| if std::env::var("LEONIDA_NATIVE_DLSS_EXPOSURE_BY_DAY").is_ok_and(|v| v.trim() == "0") { 0.0 } else { LEAST })
}

impl Kept {
    fn new(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7) -> Result<Kept, String> {
        let pass = Pass::with_buffers(device, CODE, 8, 1, 1, [0, 1])?;
        let texel = texture(device, [1, 1], DXGI_FORMAT_R32_FLOAT)?;
        let (words, back) = (buffer(device, 256, D3D12_HEAP_TYPE_DEFAULT)?, buffer(device, 256, D3D12_HEAP_TYPE_READBACK)?);
        turn(list, &texel, Is::Home, Is::Home);
        Ok(Kept { pass, texel, words, back, pictures: 0, last: None, said: None })
    }

    /// The light and the number of a picture [`BACK`] pictures ago.
    fn read(&self, at: usize) -> Option<[f32; 2]> {
        let mut p = std::ptr::null_mut();
        // SAFETY: a readback buffer of ours; the card is through with the words at that place.
        unsafe {
            self.back.Map(0, None, Some(&mut p)).ok()?;
            let words = p.cast::<[f32; 2]>().add(at).read_unaligned();
            self.back.Unmap(0, None);
            Some(words)
        }
    }
}

/// Records it into `list`, which is open: `picture` is at home, and `size` of it is drawn; the engine multiplied it by `before`. The texture for the library, at
/// home; none: it could not be made, and the library is to find the number by itself.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, picture: Seen, size: [u32; 2], before: f32, reset: bool) -> Option<ID3D12Resource> {
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if all.refused {
        return None;
    }
    if all.kept.is_none() {
        match Kept::new(device, list) {
            Ok(kept) => all.kept = Some(kept),
            Err(why) => {
                tracing::warn!("PC renderer: DLSS works out how bright the picture is by itself: {why}");
                all.refused = true;
                return None;
            }
        }
    }
    let kept = all.kept.as_mut()?;
    let now = Instant::now();
    let since = kept.last.replace(now).map(|last| now - last).filter(|since| !reset && *since <= GAP);
    let [day, night] = lights();
    let before = if before.is_finite() && before > 0.0 { before } else { 1.0 };
    let numbers = [before, day, night, MOST, since.map_or(1.0, |since| weight(since.as_secs_f32())), least()];
    let words: Vec<u32> = size.into_iter().chain(numbers.map(f32::to_bits)).collect();
    turn(list, &kept.texel, Is::Home, Is::Written);
    // SAFETY: a plain question.
    let to = unsafe { kept.words.GetGPUVirtualAddress() };
    kept.pass.run_with(device, list, &words, &[Some(picture)], &[(&kept.texel, DXGI_FORMAT_R32_FLOAT)], &[to], [1, 1]);
    turn(list, &kept.texel, Is::Written, Is::Home);
    let written = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_COMPUTE_SHADING,
        SyncAfter: D3D12_BARRIER_SYNC_COPY,
        AccessBefore: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
        AccessAfter: D3D12_BARRIER_ACCESS_COPY_SOURCE,
    };
    let again = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_COPY,
        SyncAfter: D3D12_BARRIER_SYNC_COMPUTE_SHADING,
        AccessBefore: D3D12_BARRIER_ACCESS_COPY_SOURCE,
        AccessAfter: D3D12_BARRIER_ACCESS_UNORDERED_ACCESS,
    };
    let group = |b: &D3D12_GLOBAL_BARRIER| D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: b } };
    let at = kept.pictures % BACK;
    // SAFETY: an open list of ours, buffers that stay for the run, barriers that live for the calls.
    unsafe {
        list.Barrier(&[group(&written)]);
        list.CopyBufferRegion(&kept.back, 8 * at as u64, &kept.words, 0, 8);
        list.Barrier(&[group(&again)]);
    }
    kept.pictures += 1;
    if kept.pictures > BACK
        && kept.said.is_none_or(|said| now - said >= SAYS)
        && let Some([light, number]) = kept.read(kept.pictures % BACK)
    {
        tracing::info!("PC renderer: DLSS takes the picture to be 2^{:.2} times as bright: its light is 2^{light:.2}, the engine multiplied it by {before} ({day}: the first of day, 1, and less above it; {night} and less: a night, 8)", number.log2());
        kept.said = Some(now);
    }
    Some(kept.texel.clone())
}

#[cfg(test)]
#[path = "exposure_tests.rs"]
mod tests;
