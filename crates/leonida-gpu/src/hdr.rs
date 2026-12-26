//! HDR10 presentation (`LEONIDA_HDR=1`, or `hdr = on` in `settings.ini`): queries the host display's HDR luminance
//! via `IDXGIOutput6::GetDesc1` for `XDisplayTryEnableHdrMode` and configures
//! the swap chain color space (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
//!
//! Ported from a GPL-3.0-or-later port; the settings' side, the swap chain's
//! metadata and the status are adapted from another (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_HDR_METADATA_HDR10, DXGI_HDR_METADATA_TYPE_HDR10, DXGI_OUTPUT_DESC1, IDXGIFactory1,
    IDXGIOutput6, IDXGISwapChain3, IDXGISwapChain4,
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

/// What `settings.ini` says (0: nothing yet, 1 off, 2 on).
static HDR_ASKED: AtomicU8 = AtomicU8::new(0);

/// HDR10 as `settings.ini` says, before the first HDR query.
pub fn ask_hdr(on: bool) {
    HDR_ASKED.store(if on { 2 } else { 1 }, Ordering::Release);
}

/// Whether HDR10 output was opted in: `LEONIDA_HDR`, else `settings.ini`.
pub fn hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        for name in ["LEONIDA_HDR", "DARNER_HDR"] {
            // (Empty is unset, as for the other variables of the settings.)
            if let Some(v) = std::env::var(name).ok().filter(|v| !v.trim().is_empty()) {
                return asked_on(&v);
            }
        }
        HDR_ASKED.load(Ordering::Acquire) == 2
    })
}

/// Whether a `LEONIDA_HDR` value asks for HDR10, the spaces around it left out
/// (a cmd line's `set LEONIDA_HDR=1 && ...` leaves `1 `, which kept HDR off
/// with nothing said), as `LEONIDA_HDR_PAPER_WHITE` is read.
fn asked_on(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes")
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
    fn the_peak_is_the_one_the_title_was_told() {
        use super::{NoHdr10, peak_told};
        let display = Some(Ok([0.05, 603.0, 350.0]));
        assert_eq!((peak_told(display, HDR10), peak_told(display, SDR)), (Some(603.0), Some(603.0)));
        assert_eq!(peak_told(display, REFUSED), None, "the title draws SDR");
        assert_eq!(peak_told(None, HDR10), None, "not asked yet");
        assert_eq!(peak_told(Some(Err(NoHdr10::WindowsHdrOff)), SDR), None);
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
    fn hdr_is_asked_for_by_1_or_on_with_spaces_around_it() {
        // `set LEONIDA_HDR=1 && leonida.exe ...` in cmd leaves `1 `.
        for v in ["1", "1 ", " 1", "\t1\r\n", "on", "ON", "true"] {
            assert!(asked_on(v), "{v:?} asks for HDR");
        }
        for v in ["", "0", " 0 ", "10", "off", "false"] {
            assert!(!asked_on(v), "{v:?} does not");
        }
    }

    #[test]
    fn hdr_status_says_why_hdr10_is_not_active() {
        use super::{NoHdr10, status_of};
        assert_eq!(status_of(HDR10, None), "status.hdr_active");
        assert_eq!(status_of(HDR10, Some(NoHdr10::NotAsked)), "status.hdr_active");
        assert_eq!(status_of(SDR, Some(NoHdr10::NotAsked)), "");
        for (chain, why, says) in [
            (SDR, Some(NoHdr10::NoDisplay), "status.hdr_no_display"),
            (SDR, Some(NoHdr10::WindowsHdrOff), "status.hdr_windows_off"),
            (SDR, None, "status.hdr_not_ten_bit"),
            (REFUSED, None, "status.hdr_refused"),
        ] {
            assert_eq!(status_of(chain, why), says);
            assert!(leonida_core::i18n::lookup(says).is_some(), "{says}");
        }
    }

    #[test]
    fn paper_white_follows_the_setting_and_is_held_in_range() {
        use super::{ask_paper_white, paper_white, parse_paper_white};
        for (text, nits) in [("203", Some(203.0)), (" 40 ", Some(80.0)), ("1000", Some(500.0))] {
            assert_eq!(parse_paper_white(text), nits, "{text:?}");
        }
        for text in ["", "bright", "NaN", "inf"] {
            assert_eq!(parse_paper_white(text), None, "{text:?}");
        }
        if std::env::var_os("LEONIDA_HDR_PAPER_WHITE").is_some() || std::env::var_os("DARNER_HDR_PAPER_WHITE").is_some() {
            return;
        }
        for (asked, nits) in [(Some(203.0), 203.0), (Some(1e9), 500.0), (Some(f32::NAN), 150.0), (None, 150.0)] {
            ask_paper_white(asked);
            assert_eq!(paper_white(), nits, "{asked:?}");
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

/// Why HDR10 output is not active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoHdr10 {
    /// Not opted in.
    NotAsked,
    /// The display could not be queried through DXGI.
    NoDisplay,
    /// Windows HDR was off on the display at the game's start.
    WindowsHdrOff,
}

/// How HDR10 stands, for the settings menu; empty where it is not asked for.
pub fn status() -> String {
    use leonida_core::i18n::{format, text};
    match status_of(SWAP_CHAIN.load(Ordering::Relaxed), display_query().err()) {
        "" => String::new(),
        "status.hdr_active" => format("status.hdr_active", &[&format!("{:.0}", paper_white())]),
        key => text(key).to_owned(),
    }
}

/// The text for the swap chain's state and what keeps HDR10 from being asked of it.
fn status_of(chain: u8, why: Option<NoHdr10>) -> &'static str {
    match (chain, why) {
        (HDR10, _) => "status.hdr_active",
        (_, Some(NoHdr10::NotAsked)) => "",
        (_, Some(NoHdr10::NoDisplay)) => "status.hdr_no_display",
        (_, Some(NoHdr10::WindowsHdrOff)) => "status.hdr_windows_off",
        (REFUSED, None) => "status.hdr_refused",
        // The title's picture is in 8 bits (a start does begin so).
        (_, None) => "status.hdr_not_ten_bit",
    }
}

/// SDR UI paper white brightness in nits on an HDR10 output, 80..=500:
/// `LEONIDA_HDR_PAPER_WHITE`, else the `hdr_paper_white` setting, else
/// `DARNER_HDR_PAPER_WHITE`, else 150. Read at every use, so a change from
/// the menu shows from the next frame.
pub fn paper_white() -> f32 {
    static ENV: OnceLock<(Option<f32>, Option<f32>)> = OnceLock::new();
    let (ours, darner) = *ENV.get_or_init(|| {
        let var = |name| std::env::var(name).ok().as_deref().and_then(parse_paper_white);
        (var("LEONIDA_HDR_PAPER_WHITE"), var("DARNER_HDR_PAPER_WHITE"))
    });
    let asked = match PAPER_WHITE_ASKED.load(Ordering::Relaxed) {
        0 => None,
        bits => Some(f32::from_bits(bits)),
    };
    ours.or(asked).or(darner).unwrap_or(150.0)
}

/// The paper white asked for by `settings.ini` or the menu, as `f32` bits
/// (`0`: none).
static PAPER_WHITE_ASKED: AtomicU32 = AtomicU32::new(0);

/// The paper white of `settings.ini` or the menu (`None`: the default).
/// `LEONIDA_HDR_PAPER_WHITE` wins over it.
pub fn ask_paper_white(nits: Option<f32>) {
    let bits = nits.and_then(held_paper_white).map_or(0, f32::to_bits);
    PAPER_WHITE_ASKED.store(bits, Ordering::Relaxed);
}

/// A paper white given as text: a finite number of nits, held to 80..=500.
pub fn parse_paper_white(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().and_then(held_paper_white)
}

fn held_paper_white(nits: f32) -> Option<f32> {
    nits.is_finite().then(|| nits.clamp(80.0, 500.0))
}

/// What the display is told of the picture: HDR10's primaries and the
/// luminance the title was given.
fn metadata([min, max, max_full]: [f32; 3]) -> DXGI_HDR_METADATA_HDR10 {
    let xy = |x: f64, y: f64| [(x * 50000.0).round() as u16, (y * 50000.0).round() as u16];
    let nits = |n: f32| n.clamp(0.0, 10000.0).round() as u16;
    DXGI_HDR_METADATA_HDR10 {
        RedPrimary: xy(0.708, 0.292),
        GreenPrimary: xy(0.170, 0.797),
        BluePrimary: xy(0.131, 0.046),
        WhitePoint: xy(0.3127, 0.3290),
        MaxMasteringLuminance: max.clamp(0.0, 10000.0).round() as u32,
        MinMasteringLuminance: (min.clamp(0.0, 1.0) * 10000.0).round() as u32,
        MaxContentLightLevel: nits(max),
        MaxFrameAverageLightLevel: nits(max_full),
    }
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
/// HDR10 is opted in and the Windows display is in HDR mode.
pub fn display_info() -> Option<[f32; 3]> {
    display_query().ok()
}

/// The peak the title was told, in nits, while it is not told to draw SDR; none before it has asked. Unlike
/// [`title_display_info`] this never asks the display itself: the first to ask settles which display it is, by the
/// game's window, and the title's settings are applied before there is one.
pub fn told_peak() -> Option<f32> {
    peak_told(INFO.get().copied(), SWAP_CHAIN.load(Ordering::Relaxed))
}

fn peak_told(display: Option<Result<[f32; 3], NoHdr10>>, chain: u8) -> Option<f32> {
    title_info(display?.ok(), chain).map(|[_, peak, _]| peak)
}

/// What the display said, once it has been asked.
static INFO: OnceLock<Result<[f32; 3], NoHdr10>> = OnceLock::new();

/// [`display_info`], or why there is none.
fn display_query() -> Result<[f32; 3], NoHdr10> {
    *INFO.get_or_init(|| {
        if !hdr_enabled() {
            return Err(NoHdr10::NotAsked);
        }
        let Some(d) = output_desc() else {
            tracing::warn!("HDR: could not query DXGI output; falling back to SDR");
            return Err(NoHdr10::NoDisplay);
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
            return Err(NoHdr10::WindowsHdrOff);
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
        Ok([min, max, max_full])
    })
}

/// Configures the swap chain color space for HDR10 when HDR10 is opted in
/// and the back buffer is 10-bit (`DXGI_FORMAT_R10G10B10A2_UNORM`).
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    crate::planes::output_is(format);
    let (info, ten_bit) = (display_info(), format == DXGI_FORMAT_R10G10B10A2_UNORM);
    let display = info.is_some();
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
            if let (Some(info), Ok(sc4)) = (info, swap_chain.cast::<IDXGISwapChain4>()) {
                let m = metadata(info);
                // SAFETY: our live swap chain; the struct's own bytes (plain integers).
                let set = unsafe {
                    let bytes = std::slice::from_raw_parts(std::ptr::from_ref(&m).cast::<u8>(), size_of_val(&m));
                    sc4.SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10, Some(bytes))
                };
                if let Err(e) = set {
                    tracing::debug!(error = %e, "swap chain: HDR10 metadata not set");
                }
            }
            tracing::info!(
                paper_white = paper_white(),
                "swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active"
            );
        } else {
            tracing::warn!("swap chain: HDR10 was refused twice (SetColorSpace1); SDR, and the title is told so");
        }
    }
}
