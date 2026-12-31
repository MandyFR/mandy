//! The title at the size of a screen wider than 16:9 (21:9, 32:9), or at any size it does not list.
//!
//! The title makes its picture at one of five 16:9 sizes. Given another one it keeps a 16:9 (or 21:9) camera, lays its
//! interface out for a 4K screen and cuts its loading screens. Here the size asked for is put in its list, the camera
//! and the cutscenes take the size's own shape, the interface keeps the proportions it has at 4K over the whole width,
//! the loading screens are not cut, and the pause map's cursor and signs are where they belong. What the title makes for
//! 16:9 besides (the HUD, menus and pages, films, the mini-games) is `leonida-wide`'s.
//!
//! Every change is one of the title's image in memory (build 1.0.2.1), made before the title runs, whole or not at all:
//! every byte expected is compared first ([`install`]). At a size the title lists nothing is changed ([`way`]).
//!
//! From a GPL-3.0-or-later port and the MIT mod it comes from (docs/credits.md).

mod patches;

use leonida_game::settings::title_lists;
pub use patches::{Patch, host_covers, plane_supported, ui_size};

/// What the title is given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// The output size.
    pub res: (u32, u32),
    /// The camera's field of view, times this.
    pub fov: Option<f64>,
    /// The size of the interface: 1 is that of a 4K screen, 0.8 is 20% smaller.
    pub hud_scale: Option<f64>,
    /// Loading screens zoomed to fill the screen (the title's own way), not whole with bars at the sides.
    pub loading_fill: bool,
    /// The interface plane at the interface's size ([`plane_supported`]), not at 3840x2160.
    pub plane: bool,
}

impl Options {
    pub fn new(res: (u32, u32)) -> Self {
        Self {
            res,
            fov: None,
            hud_scale: None,
            loading_fill: false,
            plane: false,
        }
    }
}

/// The least the interface goes down to: below it the menus' panels shrink and their text does not.
pub const LEAST_HUD_SCALE: f64 = 0.8;

/// The sizes the resolution option offers beside the title's own.
pub const WIDE_SIZES: [(u32, u32); 6] = [
    (5120, 2160),
    (5120, 1440),
    (3840, 1600),
    (3840, 1080),
    (3440, 1440),
    (2560, 1080),
];

/// Whether a screen of this size is one of the wide ones: clearly wider than 16:9 (17:9 is not, 18:9 is).
pub fn is_wide((w, h): (u32, u32)) -> bool {
    h != 0 && u64::from(w) * 90 > u64::from(h) * 176
}

/// A size taller than 16:9, as 16:10. Nobody has seen the title with these changes there: it gets one of its own, between bars.
pub fn is_tall((w, h): (u32, u32)) -> bool {
    u64::from(w) * 9 < u64::from(h) * 16
}

/// Whether the changes take this size at all.
fn takes(res: (u32, u32)) -> bool {
    (640..=7680).contains(&res.0)
        && (360..=4320).contains(&res.1)
        && host_covers(&Options::new(res))
}

/// The output size for a wide `monitor` whose size nobody chose: the monitor's own; where it holds too many pixels for
/// the title's pools or is past `max_pixels`, the largest of [`WIDE_SIZES`] of its shape, else its shape made smaller.
/// `None` for a monitor that is not wide.
pub fn automatic(monitor: (u32, u32), max_pixels: Option<u64>) -> Option<(u32, u32)> {
    if !is_wide(monitor) {
        return None;
    }
    let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    let fits = |&s: &(u32, u32)| takes(s) && max_pixels.is_none_or(|m| pixels(s) <= m);
    if fits(&monitor) {
        return Some(monitor);
    }
    let shape = |(w, h): (u32, u32)| f64::from(w) / f64::from(h);
    let alike = |&s: &(u32, u32)| {
        s.0 <= monitor.0 && s.1 <= monitor.1 && (shape(s) / shape(monitor) - 1.0).abs() < 0.005
    };
    let listed = WIDE_SIZES
        .into_iter()
        .filter(alike)
        .filter(fits)
        .max_by_key(|&s| pixels(s));
    listed.or_else(|| {
        let most = max_pixels.unwrap_or(u64::MAX).min(3840 * 2160);
        let part = (most as f64 / pixels(monitor) as f64).sqrt().min(1.0);
        let side = |x: u32| (f64::from(x) * part / 8.0).floor() as u32 * 8;
        Some((side(monitor.0), side(monitor.1))).filter(fits)
    })
}

/// The sizes at which the whole interface can be kept 16:9 in the middle (`apps/leonida` hooks' `ultrawide_output`).
pub const CENTRED_SIZES: [(u32, u32); 2] = leonida_game::settings::CENTRED_SIZES;

/// How an output size is given to the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// One of the title's own sizes: nothing of this crate.
    Listed,
    /// The whole interface in the middle, 16:9, as before this crate.
    Centred,
    /// This crate's changes.
    Whole,
    /// Neither can: one of the title's own sizes instead.
    No,
}

/// How `res` is given to the title; `on` is whether this crate may (`LEONIDA_ULTRAWIDE`), `centred` whether the
/// whole interface was asked for in the middle (the experimental virtual HUD). Never two at once: they change the same places.
pub fn way(res: (u32, u32), on: bool, centred: bool) -> Way {
    if title_lists(res.0, res.1) {
        Way::Listed
    } else if (centred || !on) && CENTRED_SIZES.contains(&res) {
        Way::Centred
    } else if on && takes(res) && !is_tall(res) {
        Way::Whole
    } else {
        Way::No
    }
}

/// The interface's size nearest to the one asked for that the title's pools hold at `res` (a smaller interface is a
/// larger target).
pub fn hud_scale_held(res: (u32, u32), asked: f64) -> f64 {
    let mut scale = asked.clamp(LEAST_HUD_SCALE, 2.0);
    while scale < 1.0
        && !host_covers(&Options {
            hud_scale: Some(scale),
            ..Options::new(res)
        })
    {
        scale = ((scale * 100.0).round() + 1.0) / 100.0;
    }
    scale
}

/// Makes the changes `o` asks for, and `more` (what the caller sizes from them), in the title's image of `size` bytes
/// at `base`: all of them, or none and the reason. How many.
///
/// # Safety
/// The title's image of build 1.0.2.1 is mapped at `base`, `size` bytes, and none of its code runs yet.
pub unsafe fn install(
    base: usize,
    size: usize,
    o: &Options,
    more: Vec<Patch>,
) -> Result<usize, String> {
    let read = |rva: usize, len: usize| {
        // The page of ours is outside the image, before it as well (the offset then wraps).
        let at = base.wrapping_add(rva);
        // SAFETY: inside the mapped image by the caller, or the page just made below.
        Some(unsafe { std::slice::from_raw_parts(at as *const u8, len) }.to_vec())
    };
    let take =
        |(rva, code): patches::Place| read(rva, code.length()).filter(|found| code.is(found));
    let page = patches::alloc_near(base, size, patches::HUD_MEM)
        .ok_or("no memory near the game for the interface")?;
    let mut list = patches::patch_list(o, page.wrapping_sub(base), &take)
        .map_err(|at| format!("the game's code differs at title+{at:#x}"))?;
    list.extend(more);
    let bad = patches::differing(&list, &read);
    if !bad.is_empty() {
        return Err(format!(
            "the game's code differs at {}",
            patches::offsets(&bad)
        ));
    }
    for (n, (at, old, new)) in list.iter().enumerate() {
        // SAFETY: the caller's; `old` was compared above and is again.
        if let Err(e) = unsafe { leonida_loader::patch(base.wrapping_add(*at), old, new) } {
            for (at, old, new) in list[..n].iter().rev() {
                // SAFETY: the bytes this loop wrote a moment ago.
                if let Err(back) =
                    unsafe { leonida_loader::patch(base.wrapping_add(*at), new, old) }
                {
                    return Err(format!(
                        "{e}, and title+{at:#x} could not be put back: {back}"
                    ));
                }
            }
            return Err(e.to_string());
        }
    }
    Ok(list.len())
}
