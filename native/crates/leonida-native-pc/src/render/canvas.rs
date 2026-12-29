//! Where the engine's picture lies in the window (docs/PC_RENDER.md, "Present"). The window's buffers are the canvas: as large as the picture, with
//! black beside it if the window has another shape, so that nothing is stretched. If the engine draws a larger picture than the window is for
//! (`supersampling`), the canvas is what the window is for and every pixel gets the mean of the picture's under it.
//! From an earlier port's `planes.rs`, `supersample.rs` and `mousehook.rs` (GPL-3.0-or-later).
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};

/// The picture fills the window whatever its shape is.
static STRETCHES: AtomicBool = AtomicBool::new(false);
/// A menu that stops the game has black beside it.
static PAUSE_BARS: AtomicBool = AtomicBool::new(true);
/// What the window is for if the engine's picture is larger: width, height; nought: they are the same.
static SMALLER: AtomicU64 = AtomicU64::new(0);
/// Where the program is.
static BASE: AtomicUsize = AtomicUsize::new(0);

/// How far the engine's bars are in: 0 to 1.
const BARS_IN: usize = 0x98C_16CC;
pub(crate) fn set_stretch(on: bool) {
    STRETCHES.store(on, Relaxed);
}

/// The window may have any shape: the picture takes all of it.
pub(crate) fn stretches() -> bool {
    STRETCHES.load(Relaxed)
}

pub(crate) fn set_pause_bars(on: bool) {
    PAUSE_BARS.store(on, Relaxed);
}

/// The window is for pictures of this size, and the engine's are larger.
pub(crate) fn set_smaller(size: Option<(u32, u32)>) {
    SMALLER.store(size.map_or(0, |(w, h)| u64::from(w) << 32 | u64::from(h)), Relaxed);
}

/// What the window is for, when the engine's pictures have the size `picture`.
pub(crate) fn meant_for(picture: [u32; 2]) -> [u32; 2] {
    let packed = SMALLER.load(Relaxed);
    let smaller = [(packed >> 32) as u32, packed as u32];
    let same_shape = u64::from(smaller[0]) * u64::from(picture[1]) == u64::from(picture[0]) * u64::from(smaller[1]);
    if packed != 0 && same_shape && smaller[0] < picture[0] { smaller } else { picture }
}

/// `picture`, or with its shape as large as fits on a screen of the size `screen` if it is larger. The window's buffers are never larger than the
/// screen then, and nobody but us makes a picture smaller: Windows may leave that to the display's own hardware.
pub(super) fn on_screen(picture: [u32; 2], screen: Option<[u32; 2]>) -> [u32; 2] {
    let Some(screen) = screen.filter(|n| !n.contains(&0)) else { return picture };
    let ([w, h], [across, down]) = (picture.map(u64::from), screen.map(u64::from));
    if w <= across && h <= down {
        return picture;
    }
    let fits = if w * down > h * across { [across, h * across / w] } else { [w * down / h, down] };
    fits.map(|n| n.max(1) as u32)
}

/// # Safety
/// The program of this build is mapped at `base`, for good.
pub(crate) unsafe fn install(base: usize) {
    BASE.store(base, Relaxed);
}

/// How far the engine's bars are in, if they are drawn.
fn bars_in() -> f32 {
    let base = BASE.load(Relaxed);
    if base == 0 || !crate::engine::cutscene_bars::shown() {
        return 0.0;
    }
    // SAFETY: the program of this build at `base`; a number of its data.
    let far = unsafe { ((base + BARS_IN) as *const f32).read_volatile() };
    if (0.0..=1.0).contains(&far) { far } else { 0.0 }
}

/// How much of the height is black, from above and from below, beside an interface that is narrower than the picture: all of it if a menu stops
/// the game; as much as the engine's bars take, which it draws into the interface only (for a picture of 2:1, a ninth of the height in all).
pub(super) fn beside() -> f32 {
    if PAUSE_BARS.load(Relaxed) && leonida_native_input::paused() { 1.0 } else { bars_in() / 18.0 }
}

/// How many of a window's upper rows a MacBook's camera is in, if the window takes the whole screen: those by which the screen is higher than 16:10, which
/// all of these screens are below it.
fn camera([width, height]: [u32; 2], screen: Option<[u32; 2]>) -> u32 {
    if screen == Some([width, height]) { height.saturating_sub((width * 10).div_ceil(16)) } else { 0 }
}

/// The window's buffers and where the picture lies in them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Canvas {
    pub(super) size: [u32; 2],
    /// Its upper left corner.
    pub(super) at: [u32; 2],
    pub(super) picture: [u32; 2],
}

impl Canvas {
    /// For a picture that is to be as large as `picture` in a window of the size `inside`, if that is known, on a screen of the size `screen`.
    pub(super) fn of(picture: [u32; 2], inside: Option<[u32; 2]>, screen: Option<[u32; 2]>) -> Canvas {
        let hidden = if crate::panels::on_mac() { inside.map_or(0, |inside| camera(inside, screen)) } else { 0 };
        Canvas::made(picture, inside.filter(|_| !STRETCHES.load(Relaxed)), hidden)
    }

    /// The picture lies in the middle; if so many of the window's upper rows have a camera in them (`hidden`), below that as far as there is room.
    fn made(picture: [u32; 2], inside: Option<[u32; 2]>, hidden: u32) -> Canvas {
        const LARGEST: u64 = 16384;
        let [w, h] = picture.map(u64::from);
        let whole = Canvas { size: picture, at: [0; 2], picture };
        let Some([iw, ih]) = inside.map(|n| n.map(u64::from)).filter(|n| !n.contains(&0) && w * h != 0) else { return whole };
        let (wide, narrow) = (iw * h, ih * w);
        // (A window is seldom right to the pixel: a hundredth is not seen.)
        if wide.abs_diff(narrow) * 100 <= narrow {
            return whole;
        }
        let size = if wide > narrow { [(iw * h).div_ceil(ih).min(LARGEST), h] } else { [w, (ih * w).div_ceil(iw).min(LARGEST)] };
        let spare = size[1] - h;
        let below_the_camera = (u64::from(hidden) * size[1]).div_ceil(ih).min(spare);
        Canvas { size: size.map(|n| n as u32), at: [(size[0] - w) as u32 / 2, (spare / 2).max(below_the_camera) as u32], picture }
    }

    /// The same in buffers that stay `kept` large: the window stretches them to its own shape, which makes it right again.
    pub(super) fn within(self, kept: [u32; 2]) -> Canvas {
        if self.size == kept || self.size.contains(&0) {
            return self;
        }
        let to = |n: u32, side: usize| ((u64::from(n) * u64::from(kept[side]) + u64::from(self.size[side]) / 2) / u64::from(self.size[side])) as u32;
        let at = [to(self.at[0], 0), to(self.at[1], 1)];
        let picture = [0, 1].map(|i| to(self.picture[i], i).clamp(1, kept[i] - at[i]));
        Canvas { size: kept, at, picture }
    }

    /// Nothing is beside the picture.
    pub(super) fn is_filled(&self) -> bool {
        self.at == [0; 2] && self.picture == self.size
    }

    /// Where an interface that takes `fit` of the picture's width (in the middle) lies in the window: left, top, width, height, of 1.
    pub(super) fn interface(&self, fit: f32) -> [f32; 4] {
        let [w, h] = self.size.map(|n| n as f32);
        let [pw, ph] = self.picture.map(|n| n as f32);
        [(self.at[0] as f32 + pw * (1.0 - fit) / 2.0) / w, self.at[1] as f32 / h, pw * fit / w, ph / h]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_that_stay_hold_the_picture_in_its_shape() {
        let kept = [1280, 720];
        for (picture, inside) in [([1280, 720], [1280, 800]), ([1280, 720], [1600, 720]), ([1280, 720], [1280, 720]), ([1920, 1080], [1280, 720]), ([1920, 1080], [900, 1000])] {
            let c = Canvas::made(picture, Some(inside), 0).within(kept);
            assert_eq!(c.size, kept);
            assert!(c.at[0] + c.picture[0] <= kept[0] && c.at[1] + c.picture[1] <= kept[1], "{c:?}");
            // As the window shows it, stretched to `inside`.
            let [w, h] = [0, 1].map(|i| f64::from(c.picture[i]) * f64::from(inside[i]) / f64::from(kept[i]));
            assert!((w / h - 16.0 / 9.0).abs() < 0.01, "{picture:?} in {inside:?}: {c:?}");
        }
        let same = Canvas::made([1280, 720], None, 0);
        assert_eq!(same.within(kept), same);
    }

    #[test]
    fn the_windows_buffers_are_never_larger_than_its_screen() {
        let of = |picture, screen: [u32; 2]| {
            let c = Canvas::made(on_screen(picture, Some(screen)), Some(screen), 0);
            assert!(c.size[0] <= screen[0] && c.size[1] <= screen[1], "{picture:?} on {screen:?}: {c:?}");
            (c.size, c.picture, c.is_filled())
        };
        assert_eq!(of([3840, 2160], [2560, 1440]), ([2560, 1440], [2560, 1440], true));
        assert_eq!(of([5160, 2160], [2560, 1440]), ([2560, 1440], [2560, 1071], false));
        assert_eq!(of([3840, 2160], [3440, 1440]), ([3440, 1440], [2560, 1440], false));
        assert_eq!(of([2560, 1440], [2560, 1440]), ([2560, 1440], [2560, 1440], true));
        // One that fits stays as it is, and so does every one while no screen is known.
        assert_eq!(of([1920, 1080], [2560, 1440]), ([1920, 1080], [1920, 1080], true));
        assert_eq!((on_screen([3840, 2160], None), on_screen([3840, 2160], Some([0, 0]))), ([3840, 2160], [3840, 2160]));
    }

    /// The camera of a MacBook covers the middle of the rows above the screen's 16:10. What is black anyway goes there first.
    #[test]
    fn a_macs_camera_hides_nothing_of_a_picture_that_leaves_room_for_it() {
        let own = [3456, 2234];
        assert_eq!([own, [3024, 1964], [2560, 1664], [2560, 1600], [3840, 2160]].map(|s| camera(s, Some(s))), [74, 74, 64, 0, 0]);
        assert_eq!((camera([1728, 1080], Some(own)), camera(own, None)), (0, 0), "an ordinary window");
        let at = |picture: [u32; 2]| {
            let c = Canvas::made(picture, Some(own), camera(own, Some(own)));
            (c.size, c.at, c.size[1] - c.at[1] - picture[1])
        };
        // One of the screen's shape begins right below it and ends with the screen.
        assert_eq!([[3456, 2160], [2304, 1440], [1728, 1080]].map(at), [([3456, 2234], [0, 74], 0), ([2304, 1490], [0, 50], 0), ([1728, 1117], [0, 37], 0)]);
        // One that is less high has enough black above it where it is, in the middle.
        assert_eq!(at([2560, 1440]), ([2560, 1655], [0, 107], 108));
    }

    #[test]
    fn a_window_of_another_shape_has_black_beside_the_picture() {
        let at = |picture, inside| {
            let c = Canvas::made(picture, Some(inside), 0);
            (c.size, c.at)
        };
        assert_eq!(at([2560, 1440], [3840, 2160]), ([2560, 1440], [0, 0]));
        assert_eq!(at([2560, 1440], [3440, 1440]), ([3440, 1440], [440, 0]));
        assert_eq!(at([3440, 1440], [2560, 1440]), ([3440, 1935], [0, 247]));
        assert_eq!(at([2560, 1440], [2560, 1430]), ([2560, 1440], [0, 0]), "nearly");
        assert_eq!(at([2560, 1440], [0, 0]).0, [2560, 1440], "a window that is put away");
        assert_eq!(Canvas::made([2560, 1440], None, 0).size, [2560, 1440]);
        assert_eq!(Canvas::made([5120, 1440], Some([5120, 1440]), 0).interface(1.0), [0.0, 0.0, 1.0, 1.0]);
        let [x, y, w, h] = Canvas::made([3440, 1440], Some([3440, 1440]), 0).interface(2560.0 / 3440.0);
        assert!((x - 440.0 / 3440.0).abs() < 1e-5 && (w - 2560.0 / 3440.0).abs() < 1e-5 && (y, h) == (0.0, 1.0));
        assert_eq!(Canvas::made([2560, 1440], Some([5120, 1440]), 0).interface(1.0), [0.25, 0.0, 0.5, 1.0]);
    }
}
