//! Leonida: the texture detail.
//!
//! The title asks for a streamed texture's mip levels by band, one level a band, 3 the finest, from the texture's
//! distance against thresholds that lie a factor of four apart (two in distance). Taking `k` bands off the title's
//! answer asks every streamed texture for `k` levels coarser at every distance; each level is about three quarters
//! of the nearest textures' memory. The title drops the levels through its own jobs. The budget is not touched:
//! Another port measured that lowering it made the title retry refused loads tens of thousands of times a frame.
//!
//! Off by default: [`TEXTURE_DETAIL_ENV`] is `0` (or unset) and then nothing is placed. `1` or `2` replaces the title's
//! `tex_stream_band_from_thresholds` (1.0.2.1 only, its first bytes checked before the write, the journal says
//! whether it was placed). The level is read at every band the title chooses, so [`set`] can change it later.

use std::sync::atomic::{AtomicU32, Ordering};

/// Environment variable `LEONIDA_TEXTURE_DETAIL`: 0 (default, the title's own choice), 1 or 2 levels below it.
pub const TEXTURE_DETAIL_ENV: &str = "LEONIDA_TEXTURE_DETAIL";
/// The most levels taken off: the bands are four and the coarsest stays.
pub const MOST: u32 = 2;

/// `tex_stream_band_from_thresholds`: rva in the 1.0.2.1 image and its first bytes (`test r8d, r8d; jz short`;
/// compared only, the function is replaced and not run again).
const RVA: usize = 0x4F5_0520;
const ENTRY: [u8; 5] = [0x45, 0x85, 0xC0, 0x74, 0x2C];

static DROP: AtomicU32 = AtomicU32::new(0);
/// Whether the title's band choice is this module's ([`place`] replaced it).
static PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the title's band choice was replaced, so the levels [`set`] takes off reach it.
pub fn placed() -> bool {
    PLACED.load(Ordering::Relaxed)
}

/// The levels asked for in [`TEXTURE_DETAIL_ENV`]'s value: `None` for what is not 0, 1 or 2.
pub fn parse(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|&n| n <= MOST)
}

/// Sets the levels taken off the title's choice (0 to [`MOST`]), read at the title's next band choice.
pub fn set(levels: u32) {
    let levels = levels.min(MOST);
    if DROP.swap(levels, Ordering::Relaxed) != levels {
        tracing::info!(levels, "texture detail: streamed textures below the title's choice");
    }
}

/// The levels taken off the title's choice.
pub fn current() -> u32 {
    DROP.load(Ordering::Relaxed)
}

/// The band for a texture at squared distance `d2`: the title's own (the first of `thresholds` above `d2 * scale`
/// counts the bands lost from 3, the finest), `drop` bands lower, at least 0.
pub fn band(d2: f32, thresholds: &[f32], scale: f32, drop: u32) -> u32 {
    let x = d2 * scale;
    let i = thresholds.iter().position(|&t| t > x).unwrap_or(thresholds.len());
    3u32.saturating_sub(u32::try_from(i).unwrap_or(u32::MAX)).saturating_sub(drop)
}

/// In place of `tex_stream_band_from_thresholds(d2, thresholds, n, scale) -> band`.
extern "system" fn stream_band(d2: f32, thresholds: *const f32, n: u32, scale: f32) -> u32 {
    // With none the title reads nothing (the pointer need not be one).
    let thresholds = if n == 0 {
        &[]
    } else {
        // SAFETY: the title's `n` thresholds, as the function it replaces reads them.
        unsafe { std::slice::from_raw_parts(thresholds, n as usize) }
    };
    band(d2, thresholds, scale, current())
}

/// [`TEXTURE_DETAIL_ENV`] for the image mapped at `base` whose original BLAKE3 is `hash`: places the detour when 1 or 2 is asked
/// for. Returns whether it was placed.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    let Ok(text) = std::env::var(TEXTURE_DETAIL_ENV) else {
        return false;
    };
    let Some(levels) = parse(&text) else {
        tracing::warn!(text, "{TEXTURE_DETAIL_ENV} wants 0 (the title's own), 1 or 2");
        return false;
    };
    if levels == 0 {
        return false;
    }
    // Every image the loader maps comes here (the title's DLLs too); only the 1.0.2.1 executable has the function.
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{TEXTURE_DETAIL_ENV}: not the 1.0.2.1 executable; nothing placed");
        return false;
    }
    // SAFETY: forwarded from this function's contract; the replacement has the function's signature.
    let placed = unsafe {
        crate::detour::replace_checked(
            base,
            "texture detail: tex_stream_band_from_thresholds",
            RVA,
            &ENTRY,
            stream_band as *const () as usize,
        )
    };
    if placed {
        PLACED.store(true, Ordering::Relaxed);
        set(levels);
    } else {
        tracing::warn!("{TEXTURE_DETAIL_ENV}={levels} does nothing: the title's band choice was not replaced");
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_levels_asked_for_are_zero_one_or_two() {
        assert_eq!(parse("0"), Some(0));
        assert_eq!(parse(" 2 "), Some(2));
        assert_eq!(parse("3"), None);
        assert_eq!(parse("-1"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("one"), None);
    }

    #[test]
    fn a_band_loses_one_per_threshold_passed_and_the_drop_comes_off_that() {
        let t = [1.0, 4.0, 16.0, 64.0];
        // Nearer than the first threshold: the finest band.
        assert_eq!(band(0.5, &t, 1.0, 0), 3);
        assert_eq!(band(0.5, &t, 1.0, 1), 2);
        assert_eq!(band(0.5, &t, 1.0, 2), 1);
        // Past the first two thresholds.
        assert_eq!(band(5.0, &t, 1.0, 0), 1);
        // The scale multiplies the distance; the coarsest band stays at 0, whatever the drop.
        assert_eq!(band(5.0, &t, 100.0, 0), 0);
        assert_eq!(band(5.0, &t, 1.0, 2), 0);
        assert_eq!(band(1000.0, &t, 1.0, 2), 0);
        // No thresholds: the title reads nothing and the finest band is its answer.
        assert_eq!(band(10.0, &[], 1.0, 0), 3);
        assert_eq!(band(10.0, &[], 1.0, 1), 2);
    }

    /// One test for everything that touches the global drop: tests run in parallel.
    #[test]
    fn the_hook_reads_the_titles_thresholds_by_pointer_and_the_drop_is_capped() {
        let t = [1.0f32, 4.0, 16.0];
        set(0);
        assert_eq!(stream_band(2.0, t.as_ptr(), 3, 1.0), 2);
        assert_eq!(stream_band(2.0, std::ptr::null(), 0, 1.0), 3);
        set(1);
        assert_eq!(stream_band(2.0, t.as_ptr(), 3, 1.0), 1);
        set(9);
        assert_eq!(current(), MOST);
        set(0);
    }
}
