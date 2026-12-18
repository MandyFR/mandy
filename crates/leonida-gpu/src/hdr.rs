//! HDR10 presentation (`LEONIDA_HDR=1`): queries the host display's HDR luminance
//! via `IDXGIOutput6::GetDesc1` for `XDisplayTryEnableHdrMode` and configures
//! the swap chain color space (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`),
//! with HDR10 static metadata naming the display's peak (`SetHDRMetaData`).
//! The peak is the one asked for while the game runs ([`set_peak_nits`]),
//! else `LEONIDA_HDR_PEAK_NITS`, else `LEONIDA_HDR_MAX_NITS`, else the
//! display's (its EDID, read once).
//!
//! Ported from Darner (`host/hdr.rs`, GPL-3.0-or-later).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_HDR_METADATA_HDR10, DXGI_HDR_METADATA_TYPE_HDR10, DXGI_OUTPUT_DESC1, IDXGIFactory1,
    IDXGIOutput6, IDXGISwapChain3, IDXGISwapChain4,
};
use windows::core::Interface;

static HDR_ACTIVE: AtomicBool = AtomicBool::new(false);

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
    use super::asked_on;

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
    HDR_ACTIVE.load(Ordering::Relaxed)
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

/// The HDR brightness, a factor on the scene's levels below the peak that
/// leaves the peak where it is (`LEONIDA_HDR_BRIGHTNESS`, 0.25 to 4, `1`
/// changes nothing and is the default), as `f32` bits; 0 until read.
static BRIGHTNESS: AtomicU32 = AtomicU32::new(0);

/// The HDR brightness in use ([`set_brightness`], else `LEONIDA_HDR_BRIGHTNESS`, else 1).
pub fn brightness() -> f32 {
    let word = BRIGHTNESS.load(Ordering::Relaxed);
    if word != 0 {
        return f32::from_bits(word);
    }
    let launch = launch_brightness(std::env::var("LEONIDA_HDR_BRIGHTNESS").ok().as_deref());
    // A value set in the meantime stays.
    match BRIGHTNESS.compare_exchange(0, launch.to_bits(), Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => launch,
        Err(now) => f32::from_bits(now),
    }
}

/// Sets the HDR brightness (clamped to 0.25 to 4; `None` or not finite: 1),
/// taken at the next present.
pub fn set_brightness(factor: Option<f32>) {
    BRIGHTNESS.store(brightness_of(factor).to_bits(), Ordering::Relaxed);
}

fn brightness_of(factor: Option<f32>) -> f32 {
    factor.filter(|f| f.is_finite() && *f > 0.0).map_or(1.0, |f| f.clamp(0.25, 4.0))
}

fn launch_brightness(value: Option<&str>) -> f32 {
    brightness_of(value.and_then(|v| v.trim().parse::<f32>().ok()))
}

fn output_desc() -> Option<DXGI_OUTPUT_DESC1> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let adapter = factory.EnumAdapters1(0).ok()?;
        let output = adapter.EnumOutputs(0).ok()?;
        let output6: IDXGIOutput6 = output.cast().ok()?;
        output6.GetDesc1().ok()
    }
}

/// The peak asked for while the game runs ([`set_peak_nits`]): [`PEAK_UNSET`]
/// (the launch settings decide), [`PEAK_DISPLAY`] (the display's own), else
/// the nits' `f32` bits.
static PEAK_ASKED: AtomicU32 = AtomicU32::new(PEAK_UNSET);
const PEAK_UNSET: u32 = 0;
const PEAK_DISPLAY: u32 = u32::MAX;
/// Counts the changes of [`PEAK_ASKED`]; [`METADATA_SENT`] is the count the
/// swap chain's metadata was last sent for.
static PEAK_CHANGES: AtomicU64 = AtomicU64::new(0);
static METADATA_SENT: AtomicU64 = AtomicU64::new(u64::MAX);

/// Sets the display peak, in nits, that [`display_info`] reports (to the
/// title's `XDisplayTryEnableHdrMode` and in the HDR10 metadata) from now on:
/// `Some(n)` with `n > 0` that peak (100 to 10 000 nits); `Some(0.0)` the
/// display's own, ahead of the launch settings; `None` back to the launch
/// settings (`LEONIDA_HDR_PEAK_NITS`, `LEONIDA_HDR_MAX_NITS`, the display's).
/// The metadata follows at the swap chain's next [`refresh_metadata`] or
/// [`apply_swap_chain`].
pub fn set_peak_nits(nits: Option<f32>) {
    ask_peak(&PEAK_ASKED, &PEAK_CHANGES, peak_word(nits));
}

fn peak_word(nits: Option<f32>) -> u32 {
    match nits {
        Some(n) if n.is_finite() && n > 0.0 => n.clamp(100.0, 10_000.0).to_bits(),
        Some(n) if n == 0.0 => PEAK_DISPLAY,
        _ => PEAK_UNSET,
    }
}

fn ask_peak(asked: &AtomicU32, changes: &AtomicU64, word: u32) {
    if asked.swap(word, Ordering::Relaxed) != word {
        changes.fetch_add(1, Ordering::Relaxed);
    }
}

/// The change count the metadata has yet to be sent for, if any.
fn unsent(changes: &AtomicU64, sent: &AtomicU64) -> Option<u64> {
    let now = changes.load(Ordering::Relaxed);
    (sent.load(Ordering::Relaxed) != now).then_some(now)
}

/// A nits value of the launch settings: a finite positive number, clamped to
/// `lowest..=10000`.
fn launch_nits(value: Option<&str>, lowest: f32) -> Option<f32> {
    value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|n| n.is_finite() && *n > 0.0)
        .map(|n| n.clamp(lowest, 10_000.0))
}

/// The peak that replaces the display's, if any: the one asked for while
/// the game runs, else `LEONIDA_HDR_PEAK_NITS`, else `LEONIDA_HDR_MAX_NITS`.
/// Asked for as the display's own, `LEONIDA_HDR_PEAK_NITS` is passed over
/// and `LEONIDA_HDR_MAX_NITS` (what the display is said to reach) kept.
fn peak_over(asked: u32, peak_env: Option<f32>, max_env: Option<f32>) -> Option<f32> {
    match asked {
        PEAK_UNSET => peak_env.or(max_env),
        PEAK_DISPLAY => max_env,
        bits => Some(f32::from_bits(bits)),
    }
}

/// `[min, max, max_full_frame]` with the peak replaced: the full-frame
/// level is kept at most the peak.
fn with_peak([min, max, max_full]: [f32; 3], peak: Option<f32>) -> [f32; 3] {
    match peak {
        Some(p) => [min, p, max_full.min(p)],
        None => [min, max, max_full],
    }
}

/// HDR10 static metadata for the swap chain: BT.2020 primaries and a D65
/// white (in units of 0.00002), the peak as both the mastering display's
/// and the content's, the full-frame level as the frame average's. A TV
/// that is told the content's peak is its own does not tone map the
/// picture a second time (DWM passes it on only to a full-screen swap
/// chain).
fn metadata([min, max, max_full]: [f32; 3]) -> DXGI_HDR_METADATA_HDR10 {
    let xy = |x: f32, y: f32| [(x * 50_000.0).round() as u16, (y * 50_000.0).round() as u16];
    let nits16 = |n: f32| n.clamp(0.0, 10_000.0).round() as u16;
    DXGI_HDR_METADATA_HDR10 {
        RedPrimary: xy(0.708, 0.292),
        GreenPrimary: xy(0.170, 0.797),
        BluePrimary: xy(0.131, 0.046),
        WhitePoint: xy(0.3127, 0.3290),
        MaxMasteringLuminance: max.clamp(0.0, 10_000.0).round() as u32,
        // In units of 0.0001 nits.
        MinMasteringLuminance: (min.clamp(0.0, 1.0) * 10_000.0).round() as u32,
        MaxContentLightLevel: nits16(max),
        MaxFrameAverageLightLevel: nits16(max_full),
    }
}

/// Whether the HDR10 metadata is sent (`LEONIDA_HDR_METADATA`, on; `0` turns
/// it off, as before it was sent).
fn metadata_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LEONIDA_HDR_METADATA").is_ok_and(|v| v.trim() == "0"))
}

/// Sends the HDR10 metadata of the peak in use to `swap_chain`.
fn send_metadata(swap_chain: &IDXGISwapChain3) -> bool {
    if !metadata_on() {
        return false;
    }
    let (Some(info), Ok(sc4)) = (display_info(), swap_chain.cast::<IDXGISwapChain4>()) else { return false };
    let m = metadata(info);
    // SAFETY: a live swap chain; the bytes of a struct of plain integers of ours.
    let sent = unsafe {
        let bytes = std::slice::from_raw_parts(std::ptr::from_ref(&m).cast::<u8>(), std::mem::size_of_val(&m));
        sc4.SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10, Some(bytes))
    };
    match sent {
        Ok(()) => {
            tracing::info!(max_nits = info[1], max_full_nits = info[2], "swap chain: HDR10 metadata sent");
            true
        }
        Err(e) => {
            tracing::debug!(error = %e, "swap chain: HDR10 metadata not set");
            false
        }
    }
}

/// Sends the HDR10 metadata again where the peak changed since it was last
/// sent ([`set_peak_nits`]). For the thread that presents to `swap_chain`,
/// before a present. Not called yet: the present is in `host.rs`, which
/// sends it only with the swap chain made or resized ([`apply_swap_chain`]).
#[allow(dead_code)]
pub(crate) fn refresh_metadata(swap_chain: &IDXGISwapChain3) {
    let Some(now) = unsent(&PEAK_CHANGES, &METADATA_SENT) else { return };
    if hdr_active() {
        send_metadata(swap_chain);
    }
    METADATA_SENT.store(now, Ordering::Relaxed);
}

/// Host display HDR luminance `[min, max, max_full_frame]` in nits when
/// `LEONIDA_HDR=1` and the Windows display is in HDR mode. The display's own
/// is read once; the peak in it is the one in use now ([`set_peak_nits`]).
pub fn display_info() -> Option<[f32; 3]> {
    static LAUNCH: OnceLock<(Option<f32>, Option<f32>)> = OnceLock::new();
    let display = display_own()?;
    let &(peak_env, max_env) = LAUNCH.get_or_init(|| {
        let get = |name: &str, old: &str| std::env::var(name).or_else(|_| std::env::var(old)).ok();
        (
            launch_nits(std::env::var("LEONIDA_HDR_PEAK_NITS").ok().as_deref(), 100.0),
            launch_nits(get("LEONIDA_HDR_MAX_NITS", "DARNER_HDR_MAX_NITS").as_deref(), 200.0),
        )
    });
    Some(with_peak(display, peak_over(PEAK_ASKED.load(Ordering::Relaxed), peak_env, max_env)))
}

/// The display's own `[min, max, max_full_frame]`, read once.
fn display_own() -> Option<[f32; 3]> {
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
        let min = if d.MinLuminance > 0.0 && d.MinLuminance.is_finite() {
            d.MinLuminance
        } else {
            0.001
        };
        let max = if d.MaxLuminance > 100.0 && d.MaxLuminance.is_finite() {
            d.MaxLuminance
        } else {
            1000.0
        };
        let max_full = if d.MaxFullFrameLuminance > 100.0 && d.MaxFullFrameLuminance.is_finite() {
            d.MaxFullFrameLuminance
        } else {
            max
        };
        Some([min, max, max_full])
    })
}

/// Configures the swap chain color space for HDR10 when `LEONIDA_HDR=1` is active
/// and the back buffer is 10-bit (`DXGI_FORMAT_R10G10B10A2_UNORM`).
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    let want_hdr = display_info().is_some() && format == DXGI_FORMAT_R10G10B10A2_UNORM;
    let cs = if want_hdr {
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
    } else {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    };
    let ok = unsafe { swap_chain.SetColorSpace1(cs) }.is_ok();
    HDR_ACTIVE.store(want_hdr && ok, Ordering::Relaxed);
    if want_hdr {
        if ok {
            let now = PEAK_CHANGES.load(Ordering::Relaxed);
            send_metadata(swap_chain);
            METADATA_SENT.store(now, Ordering::Relaxed);
            tracing::info!("swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active");
        } else {
            tracing::warn!("swap chain: SetColorSpace1(HDR10) failed; presenting SDR");
        }
    }
}

#[cfg(test)]
mod peak_tests {
    use super::*;

    #[test]
    fn a_changed_peak_is_counted_once_and_the_metadata_follows_it() {
        let (asked, changes, sent) = (AtomicU32::new(PEAK_UNSET), AtomicU64::new(0), AtomicU64::new(0));
        assert_eq!(unsent(&changes, &sent), None);
        ask_peak(&asked, &changes, peak_word(None));
        assert_eq!(unsent(&changes, &sent), None, "unset again is no change");
        ask_peak(&asked, &changes, peak_word(Some(600.0)));
        assert_eq!(unsent(&changes, &sent), Some(1));
        sent.store(1, Ordering::Relaxed);
        ask_peak(&asked, &changes, peak_word(Some(600.0)));
        assert_eq!(unsent(&changes, &sent), None, "the same peak again is no change");
        ask_peak(&asked, &changes, peak_word(Some(1300.0)));
        assert_eq!(f32::from_bits(asked.load(Ordering::Relaxed)), 1300.0);
        ask_peak(&asked, &changes, peak_word(Some(0.0)));
        assert_eq!(asked.load(Ordering::Relaxed), PEAK_DISPLAY);
        ask_peak(&asked, &changes, peak_word(None));
        assert_eq!(unsent(&changes, &sent), Some(4));
        // Out of range: clamped; not a number: unset.
        assert_eq!(f32::from_bits(peak_word(Some(50.0))), 100.0);
        assert_eq!(f32::from_bits(peak_word(Some(20_000.0))), 10_000.0);
        assert_eq!(peak_word(Some(f32::NAN)), PEAK_UNSET);
        assert_eq!(peak_word(Some(-5.0)), PEAK_UNSET);
    }

    #[test]
    fn the_peak_asked_for_comes_first_then_the_launch_settings_then_the_display() {
        let edid = [0.001, 600.0, 400.0];
        let at = |asked: u32, peak: Option<&str>, max: Option<&str>| {
            with_peak(edid, peak_over(asked, launch_nits(peak, 100.0), launch_nits(max, 200.0)))
        };
        assert_eq!(at(PEAK_UNSET, None, None), edid, "nothing asked: the display's");
        assert_eq!(at(PEAK_UNSET, None, Some("1000")), [0.001, 1000.0, 400.0]);
        assert_eq!(at(PEAK_UNSET, Some("1300"), Some("1000")), [0.001, 1300.0, 400.0]);
        assert_eq!(at(1400.0f32.to_bits(), Some("1300"), Some("1000")), [0.001, 1400.0, 400.0]);
        assert_eq!(at(PEAK_DISPLAY, Some("1300"), None), edid, "the display's own over the peak setting");
        assert_eq!(at(PEAK_DISPLAY, Some("1300"), Some("1000")), [0.001, 1000.0, 400.0]);
        // A peak below the full-frame level takes it down with it.
        assert_eq!(at(300.0f32.to_bits(), None, None), [0.001, 300.0, 300.0]);
        // The launch values: positive and finite, clamped.
        assert_eq!(launch_nits(Some(" 0 "), 100.0), None);
        assert_eq!(launch_nits(Some("-100"), 100.0), None);
        assert_eq!(launch_nits(Some("NaN"), 100.0), None);
        assert_eq!(launch_nits(Some("150"), 200.0), Some(200.0));
        assert_eq!(launch_nits(Some("150"), 100.0), Some(150.0));
    }

    #[test]
    fn the_metadata_names_bt2020_d65_and_the_peak() {
        let m = metadata([0.005, 1000.0, 600.0]);
        assert_eq!(m.RedPrimary, [35_400, 14_600]);
        assert_eq!(m.GreenPrimary, [8_500, 39_850]);
        assert_eq!(m.BluePrimary, [6_550, 2_300]);
        assert_eq!(m.WhitePoint, [15_635, 16_450]);
        assert_eq!(m.MaxMasteringLuminance, 1000);
        assert_eq!(m.MinMasteringLuminance, 50);
        assert_eq!(m.MaxContentLightLevel, 1000);
        assert_eq!(m.MaxFrameAverageLightLevel, 600);
    }

    #[test]
    fn the_hdr_brightness_is_neutral_unless_asked_and_clamped() {
        assert_eq!(launch_brightness(None), 1.0);
        assert_eq!(launch_brightness(Some("")), 1.0);
        assert_eq!(launch_brightness(Some("abc")), 1.0);
        assert_eq!(launch_brightness(Some("0")), 1.0);
        assert_eq!(launch_brightness(Some(" 1.5 ")), 1.5);
        assert_eq!(launch_brightness(Some("0.1")), 0.25);
        assert_eq!(launch_brightness(Some("9")), 4.0);
        assert_eq!(brightness_of(Some(f32::INFINITY)), 1.0);
    }
}
