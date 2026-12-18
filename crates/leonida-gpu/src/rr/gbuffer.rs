//! The title's G-buffer, watched while ray reconstruction is asked for
//! ([`super`]): its opaque deferred pass binds six colour targets and depth,
//! `[RGBA8 sRGB, RGBA8, RGBA8, RGBA8, RG16F, RGBA8]`. What the slots hold, as
//! read from the translations of that pass's pixel shaders:
//!
//! - 0: the diffuse albedo, `base * (1 - metalness)`, written sRGB.
//! - 1: smoothness in red; green, blue and alpha a 24-bit octahedral world
//!   normal, 12 bits a side.
//! - 2: the specular albedo, `sqrt(1 - sqrt(1 - F0))` per channel.
//! - 4: motion vectors; 3 and 5 hold nothing the guides need.
//!
//! Only formats and the title's resource addresses are looked at here; the
//! decode pass ([`super::decode`]) reads the texels.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use crate::object::This;

const RGBA8_UNORM: u32 = 28;
const RGBA8_UNORM_SRGB: u32 = 29;
const RG16_FLOAT: u32 = 34;
/// Colour targets of the pass.
const COLOURS: usize = 6;
/// The slot of the motion vectors.
const MOTION: usize = 4;
/// Albedo, normals with smoothness, specular.
const GUIDE_SLOTS: [usize; 3] = [0, 1, 2];
/// Frames a G-buffer seen stays good for (a menu or a load stops binding it).
const FRESH_FRAMES: u64 = 8;
/// Frames the largest G-buffer seen is kept over a smaller one of the same
/// formats bound meanwhile (a pass of its own at a lower size).
const REPLACED_AFTER: u64 = 2;

/// Whether a target set (eight colour formats, then 1 where depth is bound)
/// is the G-buffer: RGBA8 (sRGB or not) in slots 0 to 3 and 5, RG16F in
/// slot 4, nothing in 6 and 7, with depth. The title's decals draw into six
/// RGBA8 targets instead.
pub(crate) fn is_gbuffer(formats: &[u32; 9]) -> bool {
    let rgba8 = |f: u32| f == RGBA8_UNORM || f == RGBA8_UNORM_SRGB;
    (0..COLOURS).all(|s| if s == MOTION { formats[s] == RG16_FLOAT } else { rgba8(formats[s]) })
        && formats[COLOURS..8].iter().all(|&f| f == 0)
        && formats[8] != 0
}

static WATCHING: AtomicBool = AtomicBool::new(false);

pub(crate) fn watch(on: bool) {
    WATCHING.store(on, Relaxed);
}

/// Whether target binds are to be shown to [`targets_bound`] (`crate::draw`).
#[inline]
pub(crate) fn watching() -> bool {
    WATCHING.load(Relaxed)
}

struct Seen {
    slots: [usize; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    frame: u64,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
static SMALLER_PASSED: AtomicU64 = AtomicU64::new(0);

/// Smaller G-buffer binds passed over since the last ask.
#[cfg(feature = "diagnostics")]
pub(crate) fn smaller_passed() -> u64 {
    SMALLER_PASSED.swap(0, Relaxed)
}

/// Targets were bound: `formats` as [`is_gbuffer`] takes them, `slots` the
/// title's resources in the colour slots (0 where none).
pub(crate) fn targets_bound(formats: &[u32; 9], slots: &[usize; 8]) {
    if !watching() || !is_gbuffer(formats) {
        return;
    }
    let Some(first) = crate::resource::host_resource(slots[0] as This) else {
        return;
    };
    // SAFETY: a live host texture.
    let desc = unsafe { first.GetDesc() };
    let seen = Seen {
        slots: GUIDE_SLOTS.map(|s| slots[s]),
        albedo_srgb: formats[0] == RGBA8_UNORM_SRGB,
        size: [desc.Width as u32, desc.Height],
        frame: crate::frame::current(),
    };
    let mut kept = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if kept.is_none() {
        tracing::info!(size = ?seen.size, "DLSS Ray Reconstruction: the title's G-buffer found");
    }
    if let Some(k) = kept.as_ref()
        && (seen.size[0] < k.size[0] || seen.size[1] < k.size[1])
        && seen.frame.saturating_sub(k.frame) < REPLACED_AFTER
    {
        SMALLER_PASSED.fetch_add(1, Relaxed);
        return;
    }
    *kept = Some(seen);
}

/// Forgets the G-buffer seen (turned off, or the title remade its targets).
pub(crate) fn clear() {
    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Whether a G-buffer seen at frame `seen` of `size` can guide a `render`
/// frame at frame `now`.
fn usable(seen: u64, now: u64, size: [u32; 2], render: [u32; 2]) -> Result<(), &'static str> {
    if now.saturating_sub(seen) > FRESH_FRAMES {
        return Err("no G-buffer bound in the last frames");
    }
    if size[0] < render[0] || size[1] < render[1] {
        return Err("the G-buffer is smaller than the scene");
    }
    Ok(())
}

/// Whether each guide's texture covers the render rectangle.
pub(crate) fn guides_cover(sizes: [Option<[u64; 2]>; 3], render: [u32; 2]) -> bool {
    sizes.into_iter().all(|s| s.is_some_and(|[w, h]| w >= u64::from(render[0]) && h >= u64::from(render[1])))
}

/// The G-buffer targets the guides come from.
pub(crate) struct Guides {
    /// Title resources: albedo, normals with smoothness, specular.
    pub(crate) targets: [This; 3],
    /// The albedo target was bound sRGB.
    pub(crate) albedo_srgb: bool,
}

/// The guides for a `render`-sized frame, or why there are none.
pub(crate) fn guides(render: [u32; 2]) -> Result<Guides, &'static str> {
    let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.as_ref().ok_or("no G-buffer bound yet")?;
    usable(seen.frame, crate::frame::current(), seen.size, render)?;
    let targets = seen.slots.map(|s| s as This);
    // The title may have let a target go since it was seen.
    if targets.iter().any(|&t| !crate::resource::is_resource(t)) {
        return Err("a G-buffer target is gone");
    }
    Ok(Guides { targets, albedo_srgb: seen.albedo_srgb })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gbuffer_is_found_by_its_formats() {
        let mut f = [29, 28, 28, 28, 34, 28, 0, 0, 1];
        assert!(is_gbuffer(&f));
        f[0] = 28;
        assert!(is_gbuffer(&f));
        // No depth, a seventh target, motion vectors elsewhere, no RG16F, the lit scene: not it.
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 0, 0, 0]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 28, 0, 1]));
        assert!(!is_gbuffer(&[28, 28, 28, 28, 28, 34, 0, 0, 1]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 28, 28, 0, 0, 1]));
        assert!(!is_gbuffer(&[10, 42, 0, 0, 0, 0, 0, 0, 1]));
    }

    #[test]
    fn a_gbuffer_guides_while_fresh_and_large_enough() {
        assert!(usable(100, 100, [1707, 960], [1707, 960]).is_ok());
        assert!(usable(100, 100 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_ok());
        assert!(usable(100, 101 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_err());
        assert!(usable(100, 100, [1280, 720], [1707, 960]).is_err());
    }

    #[test]
    fn every_guide_covers_both_sides() {
        let render = [2560, 1440];
        let full = Some([2560, 1440]);
        assert!(guides_cover([full; 3], render));
        assert!(!guides_cover([full, Some([2559, 1440]), full], render));
        assert!(!guides_cover([full, full, Some([2560, 1439])], render));
        assert!(!guides_cover([full, full, None], render));
    }
}
