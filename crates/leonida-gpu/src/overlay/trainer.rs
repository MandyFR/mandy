//! The trainer menu (`leonida-menu`, F4) over the frame: against the
//! output's right side, at its top. The menu's own thread paints it
//! (premultiplied, two layers: the rows plain and the rows highlighted);
//! each present asks for its picture ([`present`]), and when its version
//! changed this hands the overlay one picture, the highlighted layer on the
//! cursor's row, in straight alpha, so that the frame shows through what
//! the menu leaves clear (the vehicle inset among it).
//!
//! The conversion to straight alpha (a few milliseconds for a 4K menu) is
//! done by a thread of this module's, not by the present.
//!
//! While the menu is closed a present reads one flag ([`leonida_menu::is_open`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};

use leonida_menu::paint::{LEFT, Layers, TOP};

/// The version of the picture last asked to be shown (0: none).
static SHOWN: AtomicU64 = AtomicU64::new(0);

/// What the converting thread is to show next, and whether the overlay holds
/// the menu: held while the overlay is told to show or to hide, so a
/// picture converted late never shows after the menu was hidden.
struct State {
    next: Option<(u64, Arc<Layers>)>,
    up: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    next: None,
    up: false,
});
static WORK: Condvar = Condvar::new();

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// For each present of an output `width` by `height`: starts the menu's
/// thread the first time the settings' `trainer` option is on (one load
/// while it is off), and shows, moves or hides its picture. What the Lua
/// mods draw is shown whether the trainer is on or not ([`mods`]).
pub(crate) fn present(width: u32, height: u32) {
    leonida_menu::start();
    leonida_menu::overlay::set_width(width);
    mods();
    let Some(frame) = leonida_menu::frame(height) else {
        if SHOWN.swap(0, Ordering::Relaxed) != 0 {
            let mut s = state();
            s.next = None;
            if std::mem::take(&mut s.up) {
                super::hide_right();
            }
        }
        return;
    };
    if SHOWN.swap(frame.version, Ordering::Relaxed) == frame.version {
        return;
    }
    let layers = frame.layers;
    let (w, h) = (layers.width, layers.height);
    if w == 0 || h == 0 || layers.pixels.len() != (2 * w * h * 4) as usize {
        return;
    }
    start_converting();
    state().next = Some((frame.version, layers));
    WORK.notify_one();
}

/// The version of the mods' drawing last shown (0: none).
static MODS_SHOWN: AtomicU64 = AtomicU64::new(0);

/// For each present: shows what the Lua mods draw (`leonida_menu::overlay`)
/// at the place their drawing says, when it changed, or hides it when they
/// draw nothing. While no mod draws, one load ([`leonida_menu::work`]).
fn mods() {
    let frame = (leonida_menu::work() & leonida_menu::LUA_DRAW != 0)
        .then(leonida_menu::overlay::frame)
        .flatten();
    let Some(frame) = frame else {
        // One read while no mod draws; the swap only once, when what they drew goes.
        if MODS_SHOWN.load(Ordering::Relaxed) != 0 && MODS_SHOWN.swap(0, Ordering::Relaxed) != 0 {
            super::hide_mods();
        }
        return;
    };
    if MODS_SHOWN.load(Ordering::Relaxed) == frame.version {
        return;
    }
    let layers = frame.layers;
    let (w, h) = (layers.width, layers.height);
    if w == 0 || h == 0 || layers.pixels.len() != (2 * w * h * 4) as usize {
        return;
    }
    // Marked shown once it is known good: a bad picture is looked at again, the one before kept meanwhile.
    MODS_SHOWN.store(frame.version, Ordering::Relaxed);
    // A drawing of the mods is small (a banner): turned straight here.
    let pixels: Arc<Vec<[u8; 4]>> = Arc::new(straight(&layers));
    let (x, y) = frame.origin.unwrap_or((0, 0));
    super::show_painted_at(
        Arc::new(move |_, _| Some((w, h, pixels.as_ref().clone()))),
        (x.max(0) as u32, y.max(0) as u32),
    );
}

/// The thread that turns each new picture straight and hands it to the
/// overlay, unless a newer one came or the menu closed meanwhile.
fn start_converting() {
    static START: Once = Once::new();
    START.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("trainer menu picture".into())
            .spawn(|| {
                loop {
                    let (version, layers) = {
                        let mut s = state();
                        loop {
                            if let Some(next) = s.next.take() {
                                break next;
                            }
                            s = WORK.wait(s).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let pixels: Arc<Vec<[u8; 4]>> = Arc::new(straight(&layers));
                    let (w, h) = (layers.width, layers.height);
                    let mut s = state();
                    if s.next.is_none() && SHOWN.load(Ordering::Relaxed) == version {
                        super::show_painted_at_right(Arc::new(move |_, _| {
                            Some((w, h, pixels.as_ref().clone()))
                        }));
                        s.up = true;
                    }
                }
            });
    });
}

/// The menu's picture as one layer of straight RGBA: the highlighted layer
/// on the cursor's row, the plain one elsewhere.
fn straight(layers: &Layers) -> Vec<[u8; 4]> {
    let (w, h) = (layers.width as usize, layers.height as usize);
    let band = layers.band_top() as usize..(layers.band_top() + layers.row_height) as usize;
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let layer = usize::from(band.contains(&y) && layers.rows > 0);
        for x in 0..w {
            let p = &layers.pixels[(y * 2 * w + layer * w + x) * 4..][..4];
            let a = u16::from(p[3]);
            let un = |c: u8| {
                (u16::from(c) * 255)
                    .checked_div(a)
                    .map_or(0, |v| v.min(255) as u8)
            };
            out.push([un(p[0]), un(p[1]), un(p[2]), p[3]]);
        }
    }
    out
}

/// Where the menu's top left corner goes on an output `width` wide, the
/// menu `w` wide at `scale`: `LEFT` from the right side and `TOP` from the
/// top (at the left side if it is too wide for that, higher if too tall).
pub(crate) fn place(scale: f32, (w, h): (u32, u32), (width, height): (u32, u32)) -> (u32, u32) {
    let (left, top) = ((LEFT * scale).round() as u32, (TOP * scale).round() as u32);
    (
        width
            .saturating_sub(w + left)
            .max(left.min(width.saturating_sub(w))),
        // Never past the bottom: a menu taller than the room under its margin moves up.
        top.min(height.saturating_sub(h)),
    )
}

pub(crate) fn scale(height: u32) -> f32 {
    leonida_menu::scale_for(height)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_menu_stands_against_the_right_side() {
        // 1080 lines, scale 1: 28 pixels from the right side and the top.
        assert_eq!(
            super::place(1.0, (400, 600), (1920, 1080)),
            (1920 - 400 - 28, 28)
        );
        // Too wide for the margin: as far right as it fits.
        assert_eq!(super::place(1.0, (1910, 600), (1920, 1080)), (10, 28));
        // Too tall for the margin: as high as it fits.
        assert_eq!(
            super::place(1.0, (400, 1070), (1920, 1080)),
            (1920 - 400 - 28, 10)
        );
    }

    #[test]
    fn the_highlighted_row_comes_from_the_second_layer() {
        // Three rows one pixel high; the second highlighted. Layer 0 is grey, layer 1 white.
        let mut pixels = Vec::new();
        for _ in 0..3 {
            pixels.extend([64, 64, 64, 255, 255, 255, 255, 255]);
        }
        let layers = leonida_menu::paint::Layers {
            width: 1,
            height: 3,
            pixels,
            rows_top: 0,
            row_height: 1,
            rows: 3,
            highlight: 1,
            band: 1,
            ..Default::default()
        };
        let out = super::straight(&layers);
        assert_eq!(
            out,
            vec![[64, 64, 64, 255], [255, 255, 255, 255], [64, 64, 64, 255]]
        );
    }

    #[test]
    fn a_premultiplied_pixel_comes_out_straight() {
        let layers = leonida_menu::paint::Layers {
            width: 1,
            height: 1,
            // Plain layer: half-solid grey (premultiplied 64 of 128); selected: unused.
            pixels: vec![64, 64, 64, 128, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(super::straight(&layers), vec![[127, 127, 127, 128]]);
    }
}
