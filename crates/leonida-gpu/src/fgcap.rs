//! A cap on the frames shown with DLSS frame generation through Streamline
//! (`LEONIDA_FG_FRAME_CAP`), off unless asked for.
//!
//! With frame generation on, each frame of the title's is shown as
//! `multiplier` pictures. Where that runs past the screen's refresh, the
//! pictures above it are dropped or tear, and on a variable-refresh screen
//! the frames leave its range: generated frames are shown unevenly. The cap
//! goes through Reflex's frame limiter (`sl::ReflexOptions::frameLimitUs`):
//! `auto` takes the screen's refresh less the usual variable-refresh margin
//! (`hz - hz^2 / 3600`: 138 at 144 Hz, 116 at 120 Hz, 224 at 240 Hz), or a
//! number names the shown rate.
//!
//! The limiter counts the pictures shown, the generated ones among them, so
//! it is given the interval of the shown rate as it is, whatever the
//! multiplier: the title's own frames come out at the cap divided by it. (On
//! an RTX 4070 Laptop at 2x, 2026-12-22, a limit of 50,000 us showed 20 to 22
//! pictures a second and one of 25,000 us 40 to 41, half of them the title's.
//! The limit was the shown interval times the multiplier before, which asked
//! for half the cap at 2x and a quarter at 4x.) It is lifted (0) when the cap
//! is off or cannot be worked out: no refresh known, or a cap that would
//! leave the title under 10 frames a second of its own.

use std::sync::OnceLock;

/// What `LEONIDA_FG_FRAME_CAP` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Off,
    Auto,
    /// A shown rate, in thousandths of a frame a second.
    Shown(u32),
}

const MIN_SHOWN_MILLIHZ: u32 = 10_000;
const MAX_SHOWN_MILLIHZ: u32 = 1_000_000;
/// Under this base rate the limiter is not used (a mistake or a screen not
/// read right, not a cap anyone wants).
const MIN_BASE_MILLIHZ: u64 = 10_000;

/// `off`/unset/blank, `auto`, or a shown rate from 10 to 1000 (decimals
/// allowed, up to three). `None` for anything else.
pub(crate) fn parse(raw: Option<&str>) -> Option<Request> {
    let Some(text) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
        return Some(Request::Off);
    };
    if text.eq_ignore_ascii_case("off") || text == "0" {
        return Some(Request::Off);
    }
    if text.eq_ignore_ascii_case("auto") || text == "1" {
        return Some(Request::Auto);
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || whole.len() > 4
        || fraction.len() > 3
        || (text.contains('.') && fraction.is_empty())
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole: u32 = whole.parse().ok()?;
    let milli = fraction
        .bytes()
        .enumerate()
        .map(|(place, digit)| u32::from(digit - b'0') * 10u32.pow(2 - place as u32))
        .sum::<u32>();
    let shown = whole.checked_mul(1000)?.checked_add(milli)?;
    (MIN_SHOWN_MILLIHZ..=MAX_SHOWN_MILLIHZ).contains(&shown).then_some(Request::Shown(shown))
}

/// The request of this run, read once.
pub(crate) fn request() -> Request {
    static REQUEST: OnceLock<Request> = OnceLock::new();
    *REQUEST.get_or_init(|| {
        let raw = std::env::var("LEONIDA_FG_FRAME_CAP").ok();
        let request = parse(raw.as_deref()).unwrap_or_else(|| {
            tracing::warn!(value = ?raw, "LEONIDA_FG_FRAME_CAP is not off, auto or a shown rate of 10 to 1000: the cap stays off");
            Request::Off
        });
        if request != Request::Off {
            tracing::info!(?request, "frame generation: shown frames capped through Reflex's frame limiter (LEONIDA_FG_FRAME_CAP)");
        }
        request
    })
}

/// The shown rate the cap keeps to, in thousandths of a frame a second:
/// `auto` from the screen's refresh (`refresh_millihz`), else the number
/// asked. `None` when off or the refresh is not known.
pub(crate) fn shown_millihz(request: Request, refresh_millihz: Option<u32>) -> Option<u64> {
    match request {
        Request::Off => None,
        Request::Shown(shown) => Some(u64::from(shown)),
        Request::Auto => {
            let hz = u64::from(refresh_millihz.filter(|&r| r > 1000)?);
            // hz - hz^2 / 3600, in thousandths: (h/1000)^2/3600*1000 = h^2/3_600_000.
            Some(hz.saturating_sub(hz * hz / 3_600_000))
        }
    }
}

/// Reflex's frame limit for the cap, in microseconds, with each of the
/// title's frames shown as `multiplier` pictures (1: none generated): the
/// time between two pictures shown, which is what the limiter counts. The
/// multiplier only says whether the title keeps a base rate worth limiting.
/// 0: no limit.
pub(crate) fn interval_us(request: Request, refresh_millihz: Option<u32>, multiplier: u32) -> u32 {
    let Some(shown) = shown_millihz(request, refresh_millihz) else { return 0 };
    if shown / u64::from(multiplier.clamp(1, 6)) < MIN_BASE_MILLIHZ {
        return 0;
    }
    // 1 s / shown, rounded up: never a hair faster than the cap.
    u32::try_from(1_000_000_000u64.div_ceil(shown)).unwrap_or(0)
}

/// The refresh of the screen window `hwnd` is on, in thousandths of a
/// frame a second (whole hertz: what the display mode gives). Read again
/// when the window moves to another screen, and every few seconds: the same
/// screen can be given another refresh.
pub(crate) fn refresh_of(hwnd: windows::Win32::Foundation::HWND) -> Option<u32> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW,
        MonitorFromWindow,
    };
    const KEPT: Duration = Duration::from_secs(5);
    static LAST: Mutex<Option<(isize, Option<u32>, Instant)>> = Mutex::new(None);
    // SAFETY: a plain query of a window handle (an invalid one gives the nearest screen).
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let key = monitor.0 as isize;
    let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((seen, hz, read)) = *last
        && seen == key
        && read.elapsed() < KEPT
    {
        return hz;
    }
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: structures with their sizes set, filled by the calls; the
    // device name is the one the first gave, terminated.
    let hz = unsafe {
        (GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool()
            && EnumDisplaySettingsW(windows::core::PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool())
        .then_some(mode.dmDisplayFrequency)
    }
    .filter(|&hz| hz > 1)
    .map(|hz| hz * 1000);
    if !matches!(*last, Some((seen, was, _)) if seen == key && was == hz) {
        tracing::info!(refresh_hz = hz.map(|h| h / 1000), "frame generation: the screen the window is on (LEONIDA_FG_FRAME_CAP)");
    }
    *last = Some((key, hz, Instant::now()));
    hz
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cap_is_off_unless_asked_and_a_bad_value_is_refused() {
        assert_eq!(parse(None), Some(Request::Off));
        assert_eq!(parse(Some(" ")), Some(Request::Off));
        assert_eq!(parse(Some("off")), Some(Request::Off));
        assert_eq!(parse(Some("0")), Some(Request::Off));
        assert_eq!(parse(Some("AUTO")), Some(Request::Auto));
        assert_eq!(parse(Some("1")), Some(Request::Auto));
        assert_eq!(parse(Some("138")), Some(Request::Shown(138_000)));
        assert_eq!(parse(Some("59.94")), Some(Request::Shown(59_940)));
        assert_eq!(parse(Some("9")), None);
        assert_eq!(parse(Some("1001")), None);
        assert_eq!(parse(Some("60.")), None);
        assert_eq!(parse(Some("60.1234")), None);
        assert_eq!(parse(Some("-60")), None);
        assert_eq!(parse(Some("fast")), None);
    }

    #[test]
    fn auto_keeps_the_usual_margin_under_the_refresh() {
        assert_eq!(shown_millihz(Request::Auto, Some(144_000)), Some(138_240));
        assert_eq!(shown_millihz(Request::Auto, Some(120_000)), Some(116_000));
        assert_eq!(shown_millihz(Request::Auto, Some(240_000)), Some(224_000));
        assert_eq!(shown_millihz(Request::Auto, Some(60_000)), Some(59_000));
        assert_eq!(shown_millihz(Request::Auto, None), None);
        assert_eq!(shown_millihz(Request::Off, Some(144_000)), None);
        assert_eq!(shown_millihz(Request::Shown(100_000), None), Some(100_000));
    }

    /// What the limiter makes of a limit: pictures shown a second, and the
    /// title's own among them.
    fn paced(us: u32, multiplier: u32) -> (f64, f64) {
        let shown = 1e6 / f64::from(us);
        (shown, shown / f64::from(multiplier))
    }

    /// 2026-12-22, `LEONIDA_FG_FRAME_CAP=40` at 2x: 20 pictures a second, ten
    /// of them the title's.
    #[test]
    fn a_cap_of_40_at_2x_shows_40_of_which_20_are_the_titles() {
        let us = interval_us(Request::Shown(40_000), None, 2);
        assert_eq!(us, 25_000);
        assert_eq!(paced(us, 2), (40.0, 20.0));
        // As measured with that limit, and with the one it was given before.
        assert_eq!(paced(50_000, 2), (20.0, 10.0));
    }

    #[test]
    fn the_limit_is_the_shown_rates_whatever_the_multiplier() {
        // 144 Hz, auto: 138.24 shown, at 2x to 6x and with none generated.
        for multiplier in 1..=6 {
            let us = interval_us(Request::Auto, Some(144_000), multiplier);
            assert_eq!(us, 7_234);
            let (shown, own) = paced(us, multiplier);
            assert!(shown <= 138.24 && shown > 138.2, "{shown}");
            assert!((own * f64::from(multiplier) - shown).abs() < 1e-9);
        }
        assert_eq!(interval_us(Request::Shown(120_000), None, 1), 8_334);
        // Off, or no refresh known with auto: no limit.
        assert_eq!(interval_us(Request::Off, Some(144_000), 2), 0);
        assert_eq!(interval_us(Request::Auto, None, 2), 0);
        // The title left under 10 frames a second: not a cap anyone wants.
        assert_eq!(interval_us(Request::Shown(30_000), None, 4), 0);
        assert_ne!(interval_us(Request::Shown(30_000), None, 3), 0);
        // The multiplier is held to what DLSS-G gives (6x at most).
        assert_ne!(interval_us(Request::Shown(60_000), None, 9), 0);
    }
}
