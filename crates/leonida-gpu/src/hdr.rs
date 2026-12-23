//! HDR10 presentation (`LEONIDA_HDR=1`): queries the host display's HDR luminance
//! via `IDXGIOutput6::GetDesc1` for `XDisplayTryEnableHdrMode` and configures
//! the swap chain color space (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
//!
//! Ported from Darner (`host/hdr.rs`, GPL-3.0-or-later).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_OUTPUT_DESC1, IDXGIFactory1, IDXGIOutput6, IDXGISwapChain3,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible};
use windows::core::{BOOL, Interface};

/// What became of the last swap chain's colour space ([`chain_after`]): one answer for the picture, the frame
/// generators and the title.
static SWAP_CHAIN: AtomicU8 = AtomicU8::new(SDR);
/// SDR, or no swap chain yet.
const SDR: u8 = 0;
/// HDR10 was refused for a 10-bit picture.
const REFUSED: u8 = 1;
const HDR10: u8 = 2;

/// Whether HDR10 output was opted in via `LEONIDA_HDR=1`.
pub fn hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LEONIDA_HDR").is_ok_and(|v| asked_on(&v))
            || std::env::var("DARNER_HDR").is_ok_and(|v| asked_on(&v))
    })
}

/// Whether a `LEONIDA_HDR` value asks for HDR10: `1`, the spaces around it
/// left out (a cmd line's `set LEONIDA_HDR=1 && ...` leaves `1 `, which kept
/// HDR off with nothing said), as `LEONIDA_HDR_PAPER_WHITE` is read.
fn asked_on(value: &str) -> bool {
    value.trim() == "1"
}

#[cfg(test)]
mod tests {
    use super::{HDR10, REFUSED, SDR, asked_on, chain_after, display_of, set_within, title_info};

    #[test]
    fn the_display_is_the_one_that_holds_the_window() {
        let (left, right) = ([0, 0, 1920, 1080], [1920, 0, 3840, 1080]);
        let both = [left, right];
        assert_eq!(display_of([100, 100, 1000, 900], &both), Some(0));
        assert_eq!(display_of([1500, 100, 2900, 900], &both), Some(1), "420 columns on one, 980 on the other");
        assert_eq!(display_of([1500, 100, 2300, 900], &both), Some(0), "420 and 380");
        assert_eq!(display_of([1420, 0, 2420, 1080], &both), Some(0), "equal: the first");
        // No window yet: the main display, whose corner is 0, 0, wherever it is in the list.
        assert_eq!(display_of([0, 0, 1, 1], &[right, left]), Some(1));
        // On none of them: the nearest. No display: none.
        assert_eq!(display_of([4000, 0, 4100, 100], &both), Some(1));
        assert_eq!(display_of([-500, 0, -400, 100], &both), Some(0));
        assert_eq!(display_of(left, &[]), None);
    }

    #[test]
    fn a_refusal_is_told_to_the_title_until_a_ten_bit_picture_gets_hdr() {
        let info = [0.001, 1000.0, 400.0];
        // Before a swap chain, and through a start in 8 bits, the display alone says.
        assert_eq!(title_info(Some(info), SDR), Some(info));
        let start = chain_after(SDR, true, false, true);
        assert_eq!((start, title_info(Some(info), start)), (SDR, Some(info)));
        // Refused for a 10-bit picture: SDR for the title, whose 8-bit picture afterwards changes nothing.
        let refused = chain_after(start, true, true, false);
        assert_eq!((refused, title_info(Some(info), refused)), (REFUSED, None));
        let after = chain_after(refused, true, false, true);
        assert_eq!((after, title_info(Some(info), after)), (REFUSED, None));
        // A 10-bit picture asks again.
        let taken = chain_after(after, true, true, true);
        assert_eq!((taken, title_info(Some(info), taken)), (HDR10, Some(info)));
        assert_eq!(chain_after(taken, true, false, true), SDR);
        // No HDR display, or HDR not asked for: never refused.
        assert_eq!(chain_after(refused, false, true, true), SDR);
        assert_eq!(title_info(None, SDR), None);
    }

    #[test]
    fn hdr10_is_asked_for_twice_and_sdr_once() {
        let asked = |hdr10: bool, answers: &[bool]| {
            let mut left = answers.iter();
            let took = set_within(hdr10, || *left.next().expect("asked more often than that"));
            (took, answers.len() - left.len())
        };
        assert_eq!(asked(true, &[true]), (true, 1));
        assert_eq!(asked(true, &[false, true]), (true, 2));
        assert_eq!(asked(true, &[false, false]), (false, 2));
        assert_eq!(asked(false, &[false]), (false, 1));
    }

    #[test]
    fn hdr_is_asked_for_by_1_with_spaces_around_it() {
        // `set LEONIDA_HDR=1 && leonida.exe ...` in cmd leaves `1 `.
        for v in ["1", "1 ", " 1", "\t1\r\n"] {
            assert!(asked_on(v), "{v:?} asks for HDR");
        }
        for v in ["", "0", " 0 ", "10", "on"] {
            assert!(!asked_on(v), "{v:?} does not");
        }
    }
}

/// Whether the swap chain is currently presenting in HDR10 (PQ / BT.2020).
pub fn hdr_active() -> bool {
    SWAP_CHAIN.load(Ordering::Relaxed) == HDR10
}

/// What the title is told when it asks for HDR ([`display_info`], which it chooses its picture's format by): none once
/// the swap chain has refused HDR10, or it would go on drawing HDR10 values into an SDR picture. Adapted from a
/// GPL-3.0-or-later port (docs/credits.md).
pub fn title_display_info() -> Option<[f32; 3]> {
    title_info(display_info(), SWAP_CHAIN.load(Ordering::Relaxed))
}

fn title_info(display: Option<[f32; 3]>, chain: u8) -> Option<[f32; 3]> {
    display.filter(|_| chain != REFUSED)
}

/// [`SWAP_CHAIN`] after the colour space of a swap chain was set (`ok`), with an HDR `display` or none. A refusal lasts
/// through the SDR pictures that come of it, until a 10-bit one asks again.
fn chain_after(before: u8, display: bool, ten_bit: bool, ok: bool) -> u8 {
    match (display, ten_bit) {
        (true, true) if ok => HDR10,
        (true, true) => REFUSED,
        (true, false) if before == REFUSED => REFUSED,
        _ => SDR,
    }
}

/// Sets a colour space, HDR10's a second time when it is refused: the title draws SDR for the rest of the run then, and
/// one failure that passes must not decide that.
fn set_within(hdr10: bool, mut set: impl FnMut() -> bool) -> bool {
    set() || (hdr10 && set())
}

/// SDR UI paper white brightness in nits on an HDR10 output (`LEONIDA_HDR_PAPER_WHITE`, 80..=500, default 150).
pub fn paper_white() -> f32 {
    static NITS: OnceLock<f32> = OnceLock::new();
    *NITS.get_or_init(|| {
        std::env::var("LEONIDA_HDR_PAPER_WHITE")
            .or_else(|_| std::env::var("DARNER_HDR_PAPER_WHITE"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(150.0)
            .clamp(80.0, 500.0)
    })
}

/// A rectangle of the desktop: left, top, right, bottom.
type Rect = [i32; 4];

fn rect_of(r: RECT) -> Rect {
    [r.left, r.top, r.right, r.bottom]
}

/// The area two rectangles share.
fn shared(a: Rect, b: Rect) -> i64 {
    let w = i64::from(a[2].min(b[2])) - i64::from(a[0].max(b[0]));
    let h = i64::from(a[3].min(b[3])) - i64::from(a[1].max(b[1]));
    if w > 0 && h > 0 { w * h } else { 0 }
}

/// Which of `displays` holds `window`: the one it shares the most with (the
/// first of equals), else the one whose middle is nearest. `None`: no display.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn display_of(window: Rect, displays: &[Rect]) -> Option<usize> {
    let middle = |r: Rect| ((i64::from(r[0]) + i64::from(r[2])) / 2, (i64::from(r[1]) + i64::from(r[3])) / 2);
    let (x, y) = middle(window);
    // Least first: the area negated, then the distance.
    (0..displays.len()).min_by_key(|&i| {
        let (dx, dy) = middle(displays[i]);
        (-shared(window, displays[i]), (dx - x).pow(2) + (dy - y).pow(2))
    })
}

/// This process's largest visible window; the first pixels of the main
/// display where it has none yet.
fn window_rect() -> Rect {
    unsafe extern "system" fn seen(window: HWND, best: LPARAM) -> BOOL {
        let mut process = 0;
        let mut r = RECT::default();
        // SAFETY: plain queries on a window the system names; `best` is the caller's rectangle,
        // alive and not shared for the length of the enumeration.
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut process));
            if process == std::process::id() && IsWindowVisible(window).as_bool() && GetWindowRect(window, &mut r).is_ok() {
                let best = &mut *(best.0 as *mut Rect);
                if shared(rect_of(r), rect_of(r)) > shared(*best, *best) {
                    *best = rect_of(r);
                }
            }
        }
        true.into()
    }
    let mut best: Rect = [0, 0, 1, 1];
    // SAFETY: `seen` has the callback's signature, and `best` outlives the call.
    let _ = unsafe { EnumWindows(Some(seen), LPARAM(&raw mut best as isize)) };
    best
}

/// The display that holds the game's window, among every card's. (The first
/// card's first display was asked, whichever the game was on: a laptop whose
/// first card has no display attached had none, and HDR stayed off.)
fn output_desc() -> Option<DXGI_OUTPUT_DESC1> {
    let mut found = Vec::new();
    // SAFETY: DXGI enumeration; every interface is owned and let go here.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for adapter in (0..).map_while(|i| factory.EnumAdapters1(i).ok()) {
            for output in (0..).map_while(|i| adapter.EnumOutputs(i).ok()) {
                found.extend(output.cast::<IDXGIOutput6>().ok().and_then(|o| o.GetDesc1().ok()));
            }
        }
    }
    let displays: Vec<Rect> = found.iter().map(|d| rect_of(d.DesktopCoordinates)).collect();
    display_of(window_rect(), &displays).map(|i| found[i])
}

/// Host display HDR luminance `[min, max, max_full_frame]` in nits when
/// `LEONIDA_HDR=1` and the Windows display is in HDR mode.
pub fn display_info() -> Option<[f32; 3]> {
    static INFO: OnceLock<Option<[f32; 3]>> = OnceLock::new();
    *INFO.get_or_init(|| {
        if !hdr_enabled() {
            return None;
        }
        let Some(d) = output_desc() else {
            tracing::warn!("HDR: could not query DXGI output; falling back to SDR");
            return None;
        };
        tracing::info!(
            color_space = d.ColorSpace.0,
            min_nits = d.MinLuminance,
            max_nits = d.MaxLuminance,
            max_full_nits = d.MaxFullFrameLuminance,
            "HDR display output queried via DXGI"
        );
        if d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
            tracing::warn!(
                color_space = d.ColorSpace.0,
                "HDR: Windows display is not in HDR mode; falling back to SDR"
            );
            return None;
        }
        let override_max = std::env::var("LEONIDA_HDR_MAX_NITS")
            .or_else(|_| std::env::var("DARNER_HDR_MAX_NITS"))
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .map(|n| n.clamp(200.0, 10_000.0));
        let min = if d.MinLuminance > 0.0 && d.MinLuminance.is_finite() {
            d.MinLuminance
        } else {
            0.001
        };
        let mut max = if d.MaxLuminance > 100.0 && d.MaxLuminance.is_finite() {
            d.MaxLuminance
        } else {
            1000.0
        };
        let mut max_full = if d.MaxFullFrameLuminance > 100.0 && d.MaxFullFrameLuminance.is_finite() {
            d.MaxFullFrameLuminance
        } else {
            max
        };
        if let Some(m) = override_max {
            max = m;
            max_full = max_full.min(m);
        }
        Some([min, max, max_full])
    })
}

/// Configures the swap chain color space for HDR10 when `LEONIDA_HDR=1` is active
/// and the back buffer is 10-bit (`DXGI_FORMAT_R10G10B10A2_UNORM`).
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    crate::planes::output_is(format);
    let (display, ten_bit) = (display_info().is_some(), format == DXGI_FORMAT_R10G10B10A2_UNORM);
    let want_hdr = display && ten_bit;
    let cs = if want_hdr {
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
    } else {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    };
    // SAFETY: our live swap chain.
    let ok = set_within(want_hdr, || unsafe { swap_chain.SetColorSpace1(cs) }.is_ok());
    let before = SWAP_CHAIN.load(Ordering::Relaxed);
    SWAP_CHAIN.store(chain_after(before, display, ten_bit, ok), Ordering::Relaxed);
    if want_hdr {
        if ok {
            tracing::info!("swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active");
        } else {
            tracing::warn!("swap chain: HDR10 was refused twice (SetColorSpace1); SDR, and the title is told so");
        }
    }
}
