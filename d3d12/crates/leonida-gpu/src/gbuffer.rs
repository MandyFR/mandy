//! The title's G-buffer, watched while DLSS Ray Reconstruction is asked for (`LEONIDA_DLSS_RR=1`, `crate::rr`): its
//! guides (diffuse and specular albedo, normals, roughness) come from the targets of the title's opaque deferred pass.
//! After the dilih fork (GPL), their gpu crate's `src/gbuffer.rs` (itself ported from DropItLikeItsHot's
//! `streamline/rr.rs`).
//!
//! The set, as their pipeline list counts it (5,427 opaque deferred pipelines declare it), is `[29, 28, 28, 28, 34,
//! 28]` with depth: RGBA8 sRGB, RGBA8 x3, RG16F, RGBA8. Read from its pixel shaders' translations (theirs):
//!
//! - 0 (sRGB): `base * (1 - metalness)`, the diffuse albedo.
//! - 1: red smoothness (`1 - roughness`); green, blue, alpha a 24-bit octahedral world normal, 12 bits a side, low
//!   byte in green.
//! - 2: `sqrt(1 - sqrt(1 - F0))` per channel: the specular albedo, encoded.
//! - 4 (RG16F): motion vectors; 3 and 5: no guide.
//!
//! Against our own tracking: `crate::draw`'s `set_targets` gives the bound formats as the views name them (an sRGB
//! view of the albedo is 29) and the depth's in the ninth place, the same shape [`is_gbuffer`] reads; frame
//! generation's own G-buffer find (`crate::fg::gbuffer`) keys on the same pass (four or more targets, one RG16F, a
//! depth of that size). A set of six targets with depth and an RG16F that is not this one is said once in the log
//! ([`targets_bound`]), so a tester can tell a moved slot from a missing pass.
//!
//! Slots 0 to 2 go through `crate::rrdecode` before they are handed to ray reconstruction.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::object::This;

// DXGI formats of the title's deferred pass.
const RGBA8_UNORM: u32 = 28;
const RGBA8_UNORM_SRGB: u32 = 29;
const RG16_FLOAT: u32 = 34;
/// The G-buffer's colour targets.
const COLOUR_TARGETS: usize = 6;
/// The slot of the motion vectors.
const MOTION_SLOT: usize = 4;
/// The slots the guides are read from: albedo, normals with smoothness, specular.
pub(crate) const GUIDE_SLOTS: [usize; 3] = [0, 1, 2];

/// Frames a G-buffer seen stays good for the upscaling (its targets are the same textures from frame to frame; this
/// drops a set the title stopped binding: a menu, a load).
pub(crate) const FRESH_FRAMES: u64 = 8;

/// Whether a render target set (eight colour formats, then depth's; 0 where none) is the title's G-buffer: RGBA8
/// (sRGB or not) in slots 0 to 3 and 5, RG16F in slot 4, nothing in 6 and 7, with depth. Its blended decal pipelines
/// draw into six RGBA8 targets instead.
pub(crate) fn is_gbuffer(formats: &[u32; 9]) -> bool {
    let rgba8 = |f: u32| f == RGBA8_UNORM || f == RGBA8_UNORM_SRGB;
    (0..COLOUR_TARGETS).all(|s| if s == MOTION_SLOT { formats[s] == RG16_FLOAT } else { rgba8(formats[s]) })
        && formats[COLOUR_TARGETS..8].iter().all(|&f| f == 0)
        && formats[8] != 0
}

/// Whether a set looks like a deferred pass (six or more targets with depth, one of them RG16F) without being the
/// G-buffer [`is_gbuffer`] knows: what would tell that the title's layout is not the one this was ported for.
fn looks_deferred(formats: &[u32; 9]) -> bool {
    formats[8] != 0 && formats[..8].iter().filter(|&&f| f != 0).count() >= COLOUR_TARGETS && formats[..8].contains(&RG16_FLOAT)
}

/// Whether a G-buffer seen at frame `seen` of `size` can guide an upscaling at frame `now` of a `render`-sized scene.
pub(crate) fn usable(seen: u64, now: u64, size: [u32; 2], render: [u32; 2]) -> Result<(), &'static str> {
    if now.saturating_sub(seen) > FRESH_FRAMES {
        return Err("no G-buffer bound in the last frames");
    }
    if size[0] < render[0] || size[1] < render[1] {
        return Err("the G-buffer is smaller than the scene");
    }
    Ok(())
}

/// Binds are watched (ray reconstruction was asked for and can run).
static WATCHING: AtomicBool = AtomicBool::new(false);

pub(crate) fn watch(on: bool) {
    WATCHING.store(on, Relaxed);
}

/// Whether render target binds are to be shown to [`targets_bound`]: one load per bind otherwise.
#[inline]
pub(crate) fn watching() -> bool {
    WATCHING.load(Relaxed)
}

/// The last G-buffer bound: the title resources in the guide slots, whether the albedo target was bound sRGB, its
/// size and the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    slots: [usize; 3],
    albedo_srgb: bool,
    size: [u32; 2],
    frame: u64,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

/// Render targets were bound (`crate::draw`): `formats` as [`is_gbuffer`] takes them, `slots` the title's resources
/// in the colour slots (0 where none), `size` the first target's. Kept if they are the G-buffer.
pub(crate) fn targets_bound(formats: &[u32; 9], slots: &[usize; 8], size: [u32; 2]) {
    if !watching() {
        return;
    }
    if !is_gbuffer(formats) {
        if looks_deferred(formats) {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::info!(
                    ?formats,
                    "DLSS Ray Reconstruction: a deferred-looking target set that is not the G-buffer this knows \
                     ([29|28, 28, 28, 28, 34, 28] with depth); said once"
                );
            }
        }
        return;
    }
    if GUIDE_SLOTS.iter().any(|&s| slots[s] == 0) {
        return;
    }
    let seen = Seen {
        slots: GUIDE_SLOTS.map(|s| slots[s]),
        albedo_srgb: formats[0] == RGBA8_UNORM_SRGB,
        size,
        frame: crate::frame::current(),
    };
    let mut slot = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        tracing::info!(size = ?seen.size, ?formats, "DLSS Ray Reconstruction: the title's G-buffer found (its guides come from it)");
    }
    *slot = Some(seen);
}

/// The G-buffer targets the guides come from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Guides {
    /// Title resources: albedo, normals with smoothness, specular.
    pub targets: [This; 3],
    /// The albedo target was bound sRGB (read through an sRGB view).
    pub albedo_srgb: bool,
}

/// The guides for a `render`-sized scene; why not if there are none.
#[cfg(windows)]
pub(crate) fn guides(render: [u32; 2]) -> Result<Guides, &'static str> {
    let seen = *SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.ok_or("no G-buffer bound yet")?;
    usable(seen.frame, crate::frame::current(), seen.size, render)?;
    let targets = seen.slots.map(|s| s as This);
    // The title may have let a target go since (a slot is a resource noted up to [`FRESH_FRAMES`] ago).
    if targets.iter().any(|&t| !crate::resource::is_resource(t)) {
        return Err("a G-buffer target of a guide is gone");
    }
    Ok(Guides { targets, albedo_srgb: seen.albedo_srgb })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gbuffer_is_recognised() {
        let mut f = [29, 28, 28, 28, 34, 28, 0, 0, 45];
        assert!(is_gbuffer(&f));
        // Bound without the sRGB view.
        f[0] = 28;
        assert!(is_gbuffer(&f));
        // Our depth slot carries the depth format (any non-zero), as `crate::draw` gives it.
        assert!(is_gbuffer(&[29, 28, 28, 28, 34, 28, 0, 0, 20]));
        // Without depth, a seventh target, RG16F last, the decals' six RGBA8, the lit scene's targets: not it.
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 0, 0, 0]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 34, 28, 28, 0, 45]));
        assert!(!is_gbuffer(&[28, 28, 28, 28, 28, 34, 0, 0, 45]));
        assert!(!is_gbuffer(&[29, 28, 28, 28, 28, 28, 0, 0, 45]));
        assert!(!is_gbuffer(&[10, 42, 0, 0, 0, 0, 0, 0, 45]));
        // Typeless targets bound without a view format are not taken (their layout is not known to be this one).
        assert!(!is_gbuffer(&[27, 27, 27, 27, 34, 27, 0, 0, 45]));
    }

    #[test]
    fn a_moved_layout_is_told_apart_from_no_deferred_pass() {
        assert!(looks_deferred(&[28, 28, 28, 28, 28, 34, 0, 0, 45]));
        assert!(looks_deferred(&[29, 28, 28, 28, 34, 28, 28, 0, 45]));
        assert!(!looks_deferred(&[29, 28, 28, 28, 34, 28, 0, 0, 0]), "no depth");
        assert!(!looks_deferred(&[10, 34, 0, 0, 0, 0, 0, 0, 45]), "too few targets");
        assert!(!looks_deferred(&[28, 28, 28, 28, 28, 28, 0, 0, 45]), "no RG16F: the decals");
    }

    #[test]
    fn a_gbuffer_guides_while_fresh_and_large_enough() {
        assert!(usable(100, 100, [1707, 960], [1707, 960]).is_ok());
        assert!(usable(100, 100 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_ok());
        assert!(usable(100, 101 + FRESH_FRAMES, [2560, 1440], [1707, 960]).is_err());
        assert!(usable(100, 100, [1280, 720], [1707, 960]).is_err());
        // A frame counter that went back (a new run of the counter) is not stale.
        assert!(usable(100, 50, [1707, 960], [1707, 960]).is_ok());
    }

    #[test]
    fn only_a_gbuffer_is_kept_and_only_while_watched() {
        let slots = [11, 12, 13, 14, 15, 16, 0, 0];
        let take = || *SEEN.lock().unwrap();
        *SEEN.lock().unwrap() = None;
        watch(false);
        targets_bound(&[29, 28, 28, 28, 34, 28, 0, 0, 45], &slots, [1920, 1080]);
        assert_eq!(take(), None, "not watched");
        watch(true);
        targets_bound(&[28, 28, 28, 28, 28, 28, 0, 0, 45], &slots, [1920, 1080]);
        assert_eq!(take(), None, "the decals' set");
        targets_bound(&[29, 28, 28, 28, 34, 28, 0, 0, 45], &[11, 0, 13, 14, 15, 16, 0, 0], [1920, 1080]);
        assert_eq!(take(), None, "a guide slot without a resource");
        targets_bound(&[29, 28, 28, 28, 34, 28, 0, 0, 45], &slots, [1920, 1080]);
        let seen = take().expect("kept");
        assert_eq!((seen.slots, seen.albedo_srgb, seen.size), ([11, 12, 13], true, [1920, 1080]));
        watch(false);
        *SEEN.lock().unwrap() = None;
    }
}
