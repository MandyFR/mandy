//! What DLSS Ray Reconstruction is given, in the log once a second (`LEONIDA_RR_CHECK=1`, off by
//! default): how old the copies of the reflections' rays are, whether the water and the motion
//! vectors of the reflections went with them, what was not copied and why, and, of a pixel in
//! every 16 by 16, how many show a reflection and how many of these were given its own motion.
//! Search the log for `RR check`.
//!
//! The pixels are written by the motion pass itself and come back behind the list, without a wait:
//! the line has those of a second before.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use super::decode::Decoded;
use super::hit;
use crate::host::HostList;

/// A side of the square of pixels one is looked at of.
pub(super) const EVERY: u32 = 16;

/// `LEONIDA_RR_CHECK`: off unless `1`, `on`, `true` or `yes`. Read once.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::switch(std::env::var("LEONIDA_RR_CHECK").ok().as_deref(), false))
}

/// Seconds since the start, from 1.
fn seconds() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1
}

/// Whether `last` says a second went by since it was asked, which it then notes.
fn due(last: &AtomicU64) -> bool {
    let now = seconds();
    last.swap(now, Relaxed) != now
}

/// Whether the motion pass is to write its pixels now.
pub(super) fn wants_pixels() -> bool {
    static LAST: AtomicU64 = AtomicU64::new(0);
    on() && due(&LAST)
}

/// What the pixels looked at show, in hundredths of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shown {
    /// Smooth dry surfaces, and of these the ones given any of their image's motion.
    smooth: f32,
    smooth_moved: f32,
    /// Water, of it what was given its image's motion, and what the title's glass mask covers.
    water: f32,
    water_moved: f32,
    water_masked: f32,
}

/// What the motion pass wrote for each pixel looked at: what is there (water, with how much the
/// title's glass mask has of it; -1 a smooth dry surface; -2 another), and the image's share of its
/// vector. None for what never landed.
fn shown(pixels: &[[f32; 2]]) -> Option<Shown> {
    if pixels.first()?[1] < 0.0 {
        return None;
    }
    let of = |is: &dyn Fn(f32, f32) -> bool, all: usize| {
        let n = pixels.iter().filter(|p| is(p[0], p[1])).count();
        if all == 0 { 0.0 } else { n as f32 * 100.0 / all as f32 }
    };
    let smooth = pixels.iter().filter(|p| p[0] == -1.0).count();
    let water = pixels.iter().filter(|p| p[0] >= 0.0).count();
    Some(Shown {
        smooth: of(&|there, _| there == -1.0, pixels.len()),
        smooth_moved: of(&|there, share| there == -1.0 && share > 0.0, smooth),
        water: of(&|there, _| there >= 0.0, pixels.len()),
        water_moved: of(&|there, share| there >= 0.0 && share > 0.0, water),
        water_masked: of(&|there, _| there > 0.1, water),
    })
}

static LAST_SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

/// Pixels on their way back, held by the list that copies them.
struct Pixels(Vec<[f32; 2]>);

impl Drop for Pixels {
    fn drop(&mut self) {
        if let Some(shown) = shown(&self.0) {
            *LAST_SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(shown);
        }
    }
}

/// Records the way back of the `pixels` the motion pass wrote (`RG32F`, for unordered access), which
/// `list` holds.
pub(super) fn read(list: &HostList, device: &ID3D12Device, pixels: &ID3D12Resource) {
    const PIXEL: usize = size_of::<[f32; 2]>();
    let to_copy =
        crate::host::transition(pixels, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    // SAFETY: an open list; a texture of ours that nothing else names.
    unsafe { list.list.ResourceBarrier(&[to_copy]) };
    list.keep(pixels);
    let Some((buffer, footprint)) = crate::capture::read_back(device, &list.list, pixels) else { return };
    let (wide, high) = (footprint.Footprint.Width as usize, footprint.Footprint.Height as usize);
    // (Below zero until they land.)
    let mut back = Box::new(Pixels(vec![[0.0, -1.0]; wide * high]));
    // The vector never moves its pixels, and the list holds it past the landing.
    let into = back.0.as_mut_ptr().cast();
    list.hold(back);
    list.defer_read_back(buffer, into, [wide * PIXEL, high, wide * PIXEL]);
}

/// Upscale `now` was evaluated with `guides`.
pub(crate) fn evaluated(now: u64, guides: &Decoded) {
    static LAST: AtomicU64 = AtomicU64::new(0);
    if !on() || !due(&LAST) {
        return;
    }
    let [scene, water] = guides.given.made_at().map(|at| at.map(|at| now.saturating_sub(at)));
    let [scene_size, water_size] = hit::sizes_read();
    let [texture, size, busy] = hit::not_copied_so_far();
    let shown = *LAST_SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    tracing::info!(
        upscale = now,
        scene_rays_age = ?scene,
        water_rays_age = ?water,
        distance_given = guides.hit.is_some(),
        water_in_guides = guides.water.is_some(),
        motion_given = guides.motion.is_some(),
        scene_size_read = ?scene_size,
        water_size_read = ?water_size,
        not_copied_texture = texture,
        not_copied_size = size,
        not_copied_busy = busy,
        shown = ?shown,
        "RR check (ages in upscales; `shown` in hundredths of the pixels looked at a second ago)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_unless_asked() {
        if std::env::var_os("LEONIDA_RR_CHECK").is_none() {
            assert!(!on() && !wants_pixels());
        }
    }

    #[test]
    fn it_is_due_once_a_second() {
        let last = AtomicU64::new(0);
        assert!(due(&last), "the first time");
        last.store(seconds() - 1, Relaxed);
        assert!(due(&last));
        // (Unless the second turns between the two.)
        let asked = seconds();
        assert!(!due(&last) || seconds() != asked);
    }

    #[test]
    fn the_pixels_are_told_apart_and_those_that_never_landed_are_none() {
        assert_eq!(shown(&[[0.0, -1.0]; 4]), None);
        assert_eq!(shown(&[]), None);
        // Four smooth ones, one of them moved whole and one in part; water, two of four moved, one
        // under the mask; two others.
        let pixels = [
            [-1.0, 0.0],
            [-1.0, 1.0],
            [-1.0, 0.25],
            [-1.0, 0.0],
            [0.0, 1.0],
            [0.05, 0.0],
            [0.8, 1.0],
            [0.0, 0.0],
            [-2.0, 0.0],
            [-2.0, 0.0],
        ];
        let want = Shown { smooth: 40.0, smooth_moved: 50.0, water: 40.0, water_moved: 50.0, water_masked: 25.0 };
        assert_eq!(shown(&pixels), Some(want));
        // No water and nothing smooth: nothing over nothing.
        assert_eq!(shown(&[[-2.0, 0.0]; 3]), Some(Shown::default()));
    }
}
