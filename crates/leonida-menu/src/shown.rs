//! Leonida: the size the picture our overlays are drawn into is shown at on screen, so that the F1 menu and F3's
//! pictures take the same room on screen whatever the back buffer's size (the output resolution, the present scale,
//! frame generation's swap chain).
//!
//! A scale made for the screen is turned back into the picture's pixels: `base(shown) * picture / shown`, `base` being
//! the scale the overlay takes for a picture of that height ([`crate::settings::scale`], [`crate::hud::scale`]). Their
//! floors and ceilings then hold for the shown height, not for the back buffer's. Unknown: the picture's own height,
//! as before.

use std::sync::atomic::{AtomicU64, Ordering};

/// The shown size, width in the high half; 0: unknown.
static SHOWN: AtomicU64 = AtomicU64::new(0);

/// The renderer gives the size the picture is shown at: the game window's client area in physical pixels; `None`
/// when it cannot be read (the picture's own size is used then).
pub fn set(size: Option<(u32, u32)>) {
    let v = size
        .filter(|&(w, h)| w > 0 && h > 0)
        .map_or(0, |(w, h)| u64::from(w) << 32 | u64::from(h));
    SHOWN.store(v, Ordering::Relaxed);
}

/// The size [`set`] last gave, if known.
pub fn get() -> Option<(u32, u32)> {
    let v = SHOWN.load(Ordering::Relaxed);
    (v != 0).then_some(((v >> 32) as u32, v as u32))
}

/// The scale in the picture's pixels of an overlay whose scale for a picture of `h` lines is `base(h)`, the picture
/// being `height` lines high and shown `shown` lines high on screen (`None`: unknown, `base(height)`).
pub fn scale_on(height: u32, shown: Option<u32>, base: impl Fn(u32) -> f32) -> f32 {
    match shown {
        Some(shown) if shown > 0 && height > 0 => base(shown) * height as f32 / shown as f32,
        _ => base(height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_is_the_picture_own_height() {
        let base = |h: u32| (h as f32 / 1000.0).clamp(0.5, 2.5);
        assert_eq!(scale_on(1440, None, base), base(1440));
        assert_eq!(scale_on(1440, Some(0), base), base(1440));
    }

    #[test]
    fn the_floor_and_ceiling_hold_for_the_shown_height() {
        let base = |h: u32| (h as f32 / 1000.0).clamp(0.5, 2.5);
        // A 2880-line buffer on a 1440-line screen: 1.44 of the screen, 2.88 in the buffer (before: held at 2.5).
        assert!((scale_on(2880, Some(1440), base) - 2.88).abs() < 1e-5);
        // A 400-line buffer on a 1600-line screen: 1.6 of the screen, 0.4 in the buffer (before: 0.5).
        assert!((scale_on(400, Some(1600), base) - 0.4).abs() < 1e-5);
    }
}
