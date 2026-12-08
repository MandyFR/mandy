//! The title's life cycle. A console title is never told it is closing:
//! quitting it or launching a new game first constrains it (its
//! constrained-change routines run), then suspends it (its suspend routines
//! run, and it has a second to save) and then ends the process. Closing the
//! title's window does the same here; a new launch then starts `leonida`
//! again, which waits for this process to be gone.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(clippy::too_many_arguments)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_sys::Win32::UI::WindowsAndMessaging::{self as wm, HMENU};
use windows_sys::core::{BOOL, PCSTR, PCWSTR, w};

use crate::{HleModule, hle_export};

/// A suspend routine (`quiesced`) or a constrained-change routine
/// (`constrained`): both take a flag and the title's context.
type Routine = extern "system" fn(flag: u8, context: *mut c_void);

/// Registration id, routine and context.
type Registration = (usize, Routine, usize);

/// Each suspend routine.
static ROUTINES: Mutex<Vec<Registration>> = Mutex::new(Vec::new());

/// Each constrained-change routine.
static CONSTRAINED: Mutex<Vec<Registration>> = Mutex::new(Vec::new());

fn routines() -> MutexGuard<'static, Vec<Registration>> {
    ROUTINES.lock().unwrap_or_else(|e| e.into_inner())
}

fn constrained() -> MutexGuard<'static, Vec<Registration>> {
    CONSTRAINED.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long the console lets suspend routines run before it ends the title.
const SUSPEND_DEADLINE: Duration = Duration::from_secs(1);

/// `LEONIDA_SUSPEND_DEADLINE_MS=n`: the time the suspend routines get before the title is ended anyway (default
/// 1000, kept between 100 and 60000). A title still starting up can take longer than a second to answer a
/// suspend; a longer time shows whether it ever does, as the log line "did not finish suspending in time" does not.
fn suspend_deadline() -> Duration {
    parse_deadline(std::env::var("LEONIDA_SUSPEND_DEADLINE_MS").ok().as_deref())
}

fn parse_deadline(value: Option<&str>) -> Duration {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(SUSPEND_DEADLINE, |ms| Duration::from_millis(ms.clamp(100, 60_000)))
}

const ERROR_INVALID_PARAMETER: u32 = 87;

/// Adds `routine` to `list` and writes its registration id.
fn register(
    mut list: MutexGuard<'static, Vec<Registration>>,
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    let Some(routine) = routine else {
        return ERROR_INVALID_PARAMETER;
    };
    if registration.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    list.push((id, routine, context as usize));
    // SAFETY: checked non-null; the title passes room for its registration.
    unsafe { registration.write(id) };
    0
}

pub extern "system" fn RegisterAppStateChangeNotification(
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    register(routines(), routine, context, registration)
}

pub extern "system" fn UnregisterAppStateChangeNotification(registration: usize) {
    routines().retain(|&(id, ..)| id != registration);
}

/// The host's own version never calls the routine (a desktop app is never
/// constrained), so a title waiting for it would never suspend.
pub extern "system" fn RegisterAppConstrainedChangeNotification(
    routine: Option<Routine>,
    context: *mut c_void,
    registration: *mut usize,
) -> u32 {
    register(constrained(), routine, context, registration)
}

pub extern "system" fn UnregisterAppConstrainedChangeNotification(registration: usize) {
    constrained().retain(|&(id, ..)| id != registration);
}

/// The window procedure a title window had before ours. `leonida_gpu`'s
/// `title_window` looks for this property by its name too, to know the
/// title's window from the others of the process.
const TITLE_PROC: PCWSTR = w!("leonida.wndproc");

pub extern "system" fn CreateWindowExW(
    ex_style: u32,
    class: PCWSTR,
    name: PCWSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
) -> HWND {
    let (x, y, width, height) = fit(parent, x, y, width, height);
    // SAFETY: the title's own arguments, forwarded (the size fitted).
    let hwnd = unsafe {
        wm::CreateWindowExW(
            ex_style, class, name, style, x, y, width, height, parent, menu, instance, param,
        )
    };
    hook(hwnd);
    borderless_at_start(hwnd, parent, style);
    hwnd
}

/// See [`CreateWindowExW`].
pub extern "system" fn CreateWindowExA(
    ex_style: u32,
    class: PCSTR,
    name: PCSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
) -> HWND {
    let (x, y, width, height) = fit(parent, x, y, width, height);
    // SAFETY: the title's own arguments, forwarded (the size fitted).
    let hwnd = unsafe {
        wm::CreateWindowExA(
            ex_style, class, name, style, x, y, width, height, parent, menu, instance, param,
        )
    };
    hook(hwnd);
    borderless_at_start(hwnd, parent, style);
    hwnd
}

/// A console title sizes its window to its render target (
/// the title: 3840x2160 on a Series X), which can exceed the host's screen.
/// A top-level window larger than the work area is shrunk to fit, keeping
/// its proportions, and centred; what it shows is scaled to it (the swap
/// chain stretches). `LEONIDA_WINDOW_MAX=WIDTHxHEIGHT` applies a smaller
/// limit without changing the title's render targets.
fn fit(parent: HWND, x: i32, y: i32, width: i32, height: i32) -> (i32, i32, i32, i32) {
    // Leonida: `LEONIDA_ASPECT` gives a top-level window another shape at the height the title asks for (an
    // ultrawide monitor); what is shown in it is the presenter's business (`leonida_gpu::aspect`).
    let asked = (width, height);
    let (width, height) = match leonida_gpu::aspect::asked() {
        Some(aspect) if parent.is_null() => leonida_gpu::aspect::widened(width, height, aspect),
        _ => asked,
    };
    let shaped = (width, height) != asked;
    // Leonida: the display asked for ([`display_asked`]), for a top-level window; else the primary display.
    let number = if parent.is_null() { display_asked() } else { None };
    let chosen = number.and_then(work_area_of_display);
    if let (Some(number), None) = (number, chosen) {
        tracing::warn!(number, "LEONIDA_MONITOR names a display that is not connected: the primary one is used");
    }
    let mut area = chosen.unwrap_or_default();
    // SAFETY: `area` receives the primary monitor's work area.
    let known = chosen.is_some()
        || unsafe { wm::SystemParametersInfoW(wm::SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) } != 0;
    let limit = window_limit();
    let placed = place(&area, chosen.is_some(), (x, y), (width, height), limit);
    if !parent.is_null() || !known || placed == (x, y, width, height) {
        if shaped {
            tracing::info!(?asked, to = ?(width, height), "title window given the shape LEONIDA_ASPECT asks for");
        }
        return (x, y, width, height);
    }
    let fitted = (placed.2, placed.3);
    match chosen.and(number) {
        Some(number) => {
            let at = (placed.0, placed.1);
            tracing::info!(?asked, to = ?fitted, ?at, ?limit, number, "title window opened on the display asked for");
        }
        None => tracing::info!(?asked, width, height, to = ?fitted, ?limit, "title window fitted to the screen"),
    }
    placed
}

/// Leonida: where a top-level window asked for at `at` with `size` goes on a display whose work area is `area`:
/// shrunk to fit it (and `limit`), keeping its proportions, and centred on it. A window that fits stays where and as
/// it was asked for, unless the display was `chosen` ([`display_asked`]): then it is centred on that display too, or
/// put at its corner where the title leaves the size to the system (`CW_USEDEFAULT`, or no size at all). With the
/// corner the title's own place is gone, and with it a show state Windows reads from a `CW_USEDEFAULT` place.
fn place(
    area: &RECT,
    chosen: bool,
    at: (i32, i32),
    size: (i32, i32),
    limit: Option<(i32, i32)>,
) -> (i32, i32, i32, i32) {
    let (w, h) = fit_with_limit(area, size.0, size.1, limit);
    if !chosen && (w, h) == size {
        return (at.0, at.1, w, h);
    }
    if size.0 <= 0 || size.1 <= 0 {
        return (area.left, area.top, w, h);
    }
    let left = area.left + (area.right - area.left - w) / 2;
    let top = area.top + (area.bottom - area.top - h) / 2;
    (left, top, w, h)
}

/// Leonida: `LEONIDA_MONITOR=<n>` opens the title's window on the display Windows names `\\.\DISPLAY<n>` (1 is
/// the first; often the number Windows' display settings show, not always): fitted to that display's work area and
/// centred on it, where a window that fits the primary display is otherwise left where the title asks for it; a
/// window that starts borderless ([`fullscreen_asked`]) is then borderless over that display. Unset, not a number
/// from 1, or a display that is not connected: the primary display, as before. Read where a window is made, a few
/// times a run. The shape `auto` of the aspect switch is still the primary display's.
fn display_asked() -> Option<u32> {
    let value = std::env::var_os("LEONIDA_MONITOR")?;
    let parsed = value.to_str().and_then(parse_display);
    if parsed.is_none() {
        tracing::warn!(?value, "ignoring invalid LEONIDA_MONITOR; expected a display number, 1 or more");
    }
    parsed
}

/// Leonida: a display number as [`display_asked`] takes it: a whole number from 1, spaces around it allowed.
fn parse_display(value: &str) -> Option<u32> {
    value.trim().parse().ok().filter(|&n| n > 0)
}

/// Leonida: the number Windows gives a display, from its device name (`\\.\DISPLAY2` is 2): the digits the name ends in.
fn display_number(device: &[u16]) -> Option<u32> {
    let len = device.iter().position(|&c| c == 0).unwrap_or(device.len());
    let digits = device[..len].iter().rev().take_while(|&&c| (0x30..=0x39).contains(&c)).count();
    String::from_utf16(&device[len - digits..len]).ok()?.parse().ok()
}

/// Leonida: the work area of the display Windows numbers `display`, in screen coordinates; none if none is connected.
fn work_area_of_display(display: u32) -> Option<RECT> {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
    struct Search {
        display: u32,
        area: Option<RECT>,
    }
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, _: *mut RECT, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the caller's `Search`, alive for the whole enumeration; `info` has its size set.
        unsafe {
            let search = &mut *(search as *mut Search);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, (&raw mut info).cast()) != 0
                && display_number(&info.szDevice) == Some(search.display)
            {
                search.area = Some(info.monitorInfo.rcWork);
                return 0;
            }
        }
        1
    }
    let mut search = Search { display, area: None };
    // SAFETY: the callback only reads the monitors and writes `search`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(visit), (&raw mut search) as LPARAM);
    }
    search.area
}

/// Leonida: the size in pixels of the screen the title's window will open on ([`fit`]: the display `LEONIDA_MONITOR`
/// names when it is connected, else the primary one), its display mode, which DPI scaling does not change; none when
/// it is not read. leonida.exe reads it at the start for the output size's auto (`leonida_loader::resolution`), before
/// the title makes its window.
pub fn screen_size() -> Option<(u32, u32)> {
    let device = display_asked().and_then(device_of_display);
    let named = device.as_ref().and_then(|name| display_mode(name.as_ptr()));
    named.or_else(|| display_mode(std::ptr::null()))
}

/// The current display mode of the display `device` (a NUL-terminated device name; null: the primary display).
fn display_mode(device: *const u16) -> Option<(u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    let mut dm = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: `dm` is ours with its size set; `device` is null or a NUL-terminated name.
    let ok = unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm) } != 0;
    (ok && dm.dmPelsWidth > 0 && dm.dmPelsHeight > 0).then_some((dm.dmPelsWidth, dm.dmPelsHeight))
}

/// The device name (`\\.\DISPLAY<n>`, NUL-terminated) of the connected display Windows numbers `display`.
fn device_of_display(display: u32) -> Option<[u16; 32]> {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
    struct Search {
        display: u32,
        device: Option<[u16; 32]>,
    }
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, _: *mut RECT, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the caller's `Search`, alive for the whole enumeration; `info` has its size set.
        unsafe {
            let search = &mut *(search as *mut Search);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(monitor, (&raw mut info).cast()) != 0
                && display_number(&info.szDevice) == Some(search.display)
            {
                search.device = Some(info.szDevice);
                return 0;
            }
        }
        1
    }
    let mut search = Search { display, device: None };
    // SAFETY: the callback only reads the monitors and writes `search`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(visit), (&raw mut search) as LPARAM);
    }
    search.device
}

fn parse_window_limit(value: &str) -> Option<(i32, i32)> {
    let (width, height) = value.trim().split_once(['x', 'X'])?;
    let (width, height) = (width.trim().parse().ok()?, height.trim().parse().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn window_limit() -> Option<(i32, i32)> {
    static LIMIT: std::sync::OnceLock<Option<(i32, i32)>> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        let value = std::env::var_os("LEONIDA_WINDOW_MAX")?;
        let parsed = value.to_str().and_then(parse_window_limit);
        if parsed.is_none() {
            tracing::warn!(
                ?value,
                "ignoring invalid LEONIDA_WINDOW_MAX; expected positive WIDTHxHEIGHT"
            );
        }
        parsed
    })
}

fn fit_with_limit(
    area: &RECT,
    width: i32,
    height: i32,
    limit: Option<(i32, i32)>,
) -> (i32, i32) {
    let Some((max_width, max_height)) = limit else {
        return fit_into(area, width, height);
    };
    let bounded = RECT {
        left: 0,
        top: 0,
        right: (area.right - area.left).min(max_width),
        bottom: (area.bottom - area.top).min(max_height),
    };
    fit_into(&bounded, width, height)
}

/// `width` x `height` scaled down to fit `area`, or unchanged if it fits
/// (or is `CW_USEDEFAULT`).
fn fit_into(area: &RECT, width: i32, height: i32) -> (i32, i32) {
    let (aw, ah) = (area.right - area.left, area.bottom - area.top);
    if width <= 0 || height <= 0 || aw <= 0 || ah <= 0 || (width <= aw && height <= ah) {
        return (width, height);
    }
    let scale = f64::min(
        f64::from(aw) / f64::from(width),
        f64::from(ah) / f64::from(height),
    );
    (
        (f64::from(width) * scale) as i32,
        (f64::from(height) * scale) as i32,
    )
}

/// Puts our procedure in front of the title's.
fn hook(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: a window this thread just created. The title's procedure is
    // stored before ours can run.
    unsafe {
        let title = wm::GetWindowLongPtrW(hwnd, wm::GWLP_WNDPROC);
        wm::SetPropW(hwnd, TITLE_PROC, title as *mut c_void);
        wm::SetWindowLongPtrW(hwnd, wm::GWLP_WNDPROC, window_proc as *const () as isize);
    }
    detach_ime(hwnd);
}

/// `LEONIDA_IME_DETACH=1`: the system's input method is taken off the title's windows, so that a CJK input method
/// does not open its candidate window or take the movement and Shift keys while playing. Off by default.
pub const IME_DETACH_ENV: &str = "LEONIDA_IME_DETACH";

/// Whether [`IME_DETACH_ENV`]'s value asks for the detach: set to anything but `0`.
fn ime_detach_asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

/// Takes the input method off `hwnd` when [`IME_DETACH_ENV`] asks for it; again at each focus, since an input
/// method may attach itself back.
fn detach_ime(hwnd: HWND) {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if hwnd.is_null() || !*ASKED.get_or_init(|| ime_detach_asked(std::env::var(IME_DETACH_ENV).ok().as_deref())) {
        return;
    }
    #[link(name = "imm32")]
    unsafe extern "system" {
        fn ImmAssociateContextEx(hwnd: HWND, himc: *mut c_void, flags: u32) -> BOOL;
    }
    // SAFETY: a window of this thread; a null input context with no flag takes the input method off this window
    // only.
    unsafe {
        ImmAssociateContextEx(hwnd, std::ptr::null_mut(), 0);
    }
}

/// Leonida: a title window as it was before it went borderless (its styles and place on the screen), to be put back.
struct Windowed {
    hwnd: usize,
    style: u32,
    ex_style: u32,
    rect: RECT,
}

/// Each window that is borderless now, with what to put back: its own, so two windows do not share one place.
static WINDOWED: Mutex<Vec<Windowed>> = Mutex::new(Vec::new());

/// Whether `hwnd` is borderless now.
fn is_borderless(hwnd: HWND) -> bool {
    WINDOWED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|w| w.hwnd == hwnd as usize)
}

/// A child window, which lives inside another and never goes borderless over the monitor.
fn is_child(hwnd: HWND) -> bool {
    // SAFETY: a plain query of a window of this process.
    unsafe { wm::GetWindowLongW(hwnd, wm::GWL_STYLE) as u32 & wm::WS_CHILD != 0 }
}

/// The styles a borderless window drops: the caption, the frame and its buttons, and the edges.
const FRAMED: u32 = wm::WS_CAPTION | wm::WS_THICKFRAME | wm::WS_SYSMENU | wm::WS_MINIMIZEBOX | wm::WS_MAXIMIZEBOX;
const EDGES: u32 = wm::WS_EX_CLIENTEDGE | wm::WS_EX_WINDOWEDGE | wm::WS_EX_DLGMODALFRAME | wm::WS_EX_STATICEDGE;

/// `LEONIDA_FULLSCREEN=1` (the launcher's `-Fullscreen`, or the F1 menu): the title's window starts borderless.
fn fullscreen_asked() -> bool {
    std::env::var_os("LEONIDA_FULLSCREEN").is_some_and(|v| v == "1")
}

/// A top-level window the title made, borderless from the start when [`fullscreen_asked`].
fn borderless_at_start(hwnd: HWND, parent: HWND, style: u32) {
    if hwnd.is_null() || !parent.is_null() || style & wm::WS_CHILD != 0 || !fullscreen_asked() {
        return;
    }
    set_borderless(hwnd, true);
}

/// The whole of the monitor `hwnd` is on (most of it), in screen coordinates.
fn monitor_of(hwnd: HWND) -> Option<RECT> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    // SAFETY: plain queries; `info` has its size set.
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        (!monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcMonitor)
    }
}

/// Leonida: `hwnd` without its frame over the whole of its monitor (`on`), or back as it was. The swap chain is not
/// made again: its picture is scaled to the window as before (`LEONIDA_PRESENT_SCALE`). Whether it changed.
fn set_borderless(hwnd: HWND, on: bool) -> bool {
    let mut windowed = WINDOWED.lock().unwrap_or_else(|e| e.into_inner());
    let at = windowed.iter().position(|w| w.hwnd == hwnd as usize);
    if on == at.is_some() || (on && is_child(hwnd)) {
        return false;
    }
    // SAFETY: a window of this process; styles and places are read and set as Windows documents.
    unsafe {
        if on {
            let Some(screen) = monitor_of(hwnd) else { return false };
            let mut rect = RECT::default();
            wm::GetWindowRect(hwnd, &mut rect);
            let style = wm::GetWindowLongW(hwnd, wm::GWL_STYLE) as u32;
            let ex_style = wm::GetWindowLongW(hwnd, wm::GWL_EXSTYLE) as u32;
            windowed.push(Windowed { hwnd: hwnd as usize, style, ex_style, rect });
            wm::SetWindowLongW(hwnd, wm::GWL_STYLE, ((style & !FRAMED) | wm::WS_POPUP) as i32);
            wm::SetWindowLongW(hwnd, wm::GWL_EXSTYLE, (ex_style & !EDGES) as i32);
            wm::SetWindowPos(
                hwnd,
                wm::HWND_TOP,
                screen.left,
                screen.top,
                screen.right - screen.left,
                screen.bottom - screen.top,
                wm::SWP_FRAMECHANGED | wm::SWP_NOOWNERZORDER,
            );
            tracing::info!(screen = ?(screen.left, screen.top, screen.right - screen.left, screen.bottom - screen.top), "the title's window is borderless over its monitor (Alt+Enter: back)");
        } else {
            let Some(w) = at.map(|at| windowed.swap_remove(at)) else { return false };
            // Only the frame and the edges come back: the rest is as the window is now. A window made borderless
            // as it was made had not been shown yet, and its whole old style would hide it again.
            let style = wm::GetWindowLongW(hwnd, wm::GWL_STYLE) as u32;
            let ex_style = wm::GetWindowLongW(hwnd, wm::GWL_EXSTYLE) as u32;
            let changed = FRAMED | wm::WS_POPUP;
            wm::SetWindowLongW(hwnd, wm::GWL_STYLE, ((style & !changed) | (w.style & changed)) as i32);
            wm::SetWindowLongW(hwnd, wm::GWL_EXSTYLE, ((ex_style & !EDGES) | (w.ex_style & EDGES)) as i32);
            wm::SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                w.rect.left,
                w.rect.top,
                w.rect.right - w.rect.left,
                w.rect.bottom - w.rect.top,
                wm::SWP_FRAMECHANGED | wm::SWP_NOZORDER | wm::SWP_NOOWNERZORDER,
            );
            tracing::info!("the title's window is a window again (Alt+Enter: borderless)");
        }
    }
    true
}

/// Alt+Enter: `Some(true)` when pressed, `Some(false)` for the repeats of a held key (the key's previous state,
/// bit 30, is down).
fn alt_enter(message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<bool> {
    const VK_RETURN: usize = 0x0D;
    (message == wm::WM_SYSKEYDOWN && wparam == VK_RETURN && lparam & (1 << 29) != 0).then_some(lparam & (1 << 30) == 0)
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Leonida: Alt+Enter switches between the window and borderless fullscreen. DXGI's own Alt+Enter (an exclusive
    // fullscreen, which the presenter turns off with DXGI_MWA_NO_ALT_ENTER) left the picture frozen. Neither the
    // key, its repeats while it is held, nor its character (a beep) reaches the title. A child window is left as it
    // was, keys and all.
    if let Some(pressed) = alt_enter(message, wparam, lparam).filter(|_| !is_child(hwnd)) {
        if pressed {
            set_borderless(hwnd, !is_borderless(hwnd));
        }
        return 0;
    }
    if message == wm::WM_SYSCHAR && wparam == 0x0D && !is_child(hwnd) {
        return 0;
    }
    // A user close (close button, Alt+F4, window or taskbar menu); a
    // console title never sees one, nor a WM_CLOSE from it.
    if message == wm::WM_SYSCOMMAND && wparam & 0xFFF0 == wm::SC_CLOSE as usize {
        end_title("window closed", Box::new(|| {}));
        return 0;
    }
    // Alt or F10 puts a window into menu mode: the system runs a modal menu
    // loop on the thread that owns the window, which is the title's. The
    // title then stops (no frames, no input) until a key ends the loop, and
    // nothing shows it, since the window has no menu bar;
    // the title aborts itself about half a minute later. A console has no window
    // menu. The mouse still opens it from the title bar.
    if message == wm::WM_SYSCOMMAND && wparam & 0xFFF0 == wm::SC_KEYMENU as usize {
        return 0;
    }
    if message == wm::WM_SETFOCUS {
        detach_ime(hwnd);
    }
    // Leonida: mouse look holds the mouse (gameinput): no cursor over the picture.
    if message == wm::WM_SETCURSOR
        && (lparam & 0xFFFF) as u32 == wm::HTCLIENT
        && leonida_gpu::MOUSE_CAPTURED.load(Ordering::Relaxed)
    {
        // SAFETY: a null cursor hides it while it is over this window.
        unsafe { wm::SetCursor(std::ptr::null_mut()) };
        return 1;
    }
    // Leonida: while the F1 menu is open the mouse is the menu's: the wheel scrolls it (`leonida_gpu::MENU_WHEEL`) and
    // no mouse message reaches the title (its GameInput mouse is held still too: gameinput).
    if leonida_gpu::menu_takes_mouse(message, wparam) {
        return 0;
    }
    // SAFETY: the procedure `hook` stored, called the way the system would.
    unsafe {
        let title = wm::GetPropW(hwnd, TITLE_PROC);
        if message == wm::WM_NCDESTROY {
            wm::RemovePropW(hwnd, TITLE_PROC);
            // Leonida: a later window may get the same handle.
            WINDOWED.lock().unwrap_or_else(|e| e.into_inner()).retain(|w| w.hwnd != hwnd as usize);
        }
        let title = std::mem::transmute::<*mut c_void, wm::WNDPROC>(title);
        wm::CallWindowProcW(title, hwnd, message, wparam, lparam)
    }
}

/// Suspends the title as the console does when it ends it, runs `then`
/// (once), then ends the process. Returns at once; later calls do nothing.
pub(crate) fn end_title(why: &'static str, then: Box<dyn FnOnce() + Send>) {
    static ENDING: AtomicBool = AtomicBool::new(false);
    if ENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let constrain = constrained().clone();
    let suspend = routines().clone();
    tracing::info!(
        constrained = constrain.len(),
        routines = suspend.len(),
        "{why}: suspending the title"
    );
    // Whoever comes first (the routines or the deadline) runs `then`; the
    // other waits for it, so the process never ends halfway through.
    let then = std::sync::Arc::new(Mutex::new(Some(then)));
    let finish = move |how: &str| {
        let mut then = then.lock().unwrap_or_else(|e| e.into_inner());
        tracing::info!("{how}; ending the title");
        if let Some(then) = then.take() {
            then();
        }
        end();
    };
    let late = finish.clone();
    let deadline = suspend_deadline();
    // Not on the calling thread: titles hand the suspend to their window
    // thread and wait for it inside the routine.
    std::thread::spawn(move || {
        constrain_then_suspend(&constrain, &suspend);
        finish("title suspended");
    });
    std::thread::spawn(move || {
        std::thread::sleep(deadline);
        late("title did not finish suspending in time");
    });
}

/// Runs the constrained-change routines (constrained), then the suspend
/// routines (quiesced), as the console does when it suspends a title.
/// Grand Theft Auto VI's suspend routine waits for a state that only its
/// constrained routine brings about; called alone it never returns.
///
/// The lists are copies taken when the suspend began; each registration is read again under its lock just before
/// its call (the lock is let go for the call) and skipped once unregistered, as a routine that tears a subsystem
/// down may unregister another and free its context.
fn constrain_then_suspend(constrain: &[Registration], suspend: &[Registration]) {
    let lists = [(constrain, &CONSTRAINED), (suspend, &ROUTINES)];
    for (copied, list) in lists {
        for &(id, ..) in copied {
            let current = list.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|r| r.0 == id).copied();
            if let Some((_, routine, context)) = current {
                routine(1, context as *mut c_void);
            }
        }
    }
}

/// Set in the environment of a relaunched `leonida`: an inherited handle
/// of the process it replaces.
const RELAUNCHED_FROM: &str = "LEONIDA_RELAUNCHED_FROM";

/// Starts `leonida` again with `args` (after the title has suspended); the
/// new process waits until this one has ended.
pub(crate) fn relaunch(args: Vec<std::ffi::OsString>) {
    use windows_sys::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE};
    let mut me: HANDLE = std::ptr::null_mut();
    // SAFETY: an inheritable duplicate of our own process handle.
    let duplicated = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            GetCurrentProcess(),
            GetCurrentProcess(),
            &mut me,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    } != 0;
    let spawned = std::env::current_exe().and_then(|exe| {
        let mut command = std::process::Command::new(exe);
        command.args(&args);
        if duplicated {
            command.env(RELAUNCHED_FROM, (me as usize).to_string());
        }
        command.spawn()
    });
    match spawned {
        Ok(child) => tracing::info!(pid = child.id(), ?args, "relaunched"),
        Err(e) => tracing::warn!(%e, "relaunch failed; the title just ends"),
    }
}

/// In a relaunched `leonida`: waits (30 s at most) for the process it
/// replaces to be gone, so the two never share the title's files.
pub fn wait_for_previous() {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    let Some(handle) = std::env::var(RELAUNCHED_FROM)
        .ok()
        .and_then(|h| h.parse::<usize>().ok())
    else {
        return;
    };
    // SAFETY: removing our own variable before any other thread reads it.
    unsafe { std::env::remove_var(RELAUNCHED_FROM) };
    let handle = handle as HANDLE;
    // SAFETY: the inherited process handle the previous process gave us.
    unsafe {
        WaitForSingleObject(handle, 30_000);
        CloseHandle(handle);
    }
}

fn end() {
    // Compiled host pipelines kept for the next run.
    #[cfg(windows)]
    leonida_gpu::pipeline::save_pipeline_cache();
    // The pipelines the title created since the book was last written.
    #[cfg(windows)]
    leonida_gpu::pipeline::known::flush_on_exit();
    // SAFETY: ends this process, as the console ends a suspended title.
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "lifecycle",
        dlls: &[
            "api-ms-win-core-psm-appnotify-*",
            "ext-ms-win-rtcore-ntuser-window-*",
        ],
        exports: vec![
            hle_export!(RegisterAppStateChangeNotification),
            hle_export!(UnregisterAppStateChangeNotification),
            hle_export!(RegisterAppConstrainedChangeNotification),
            hle_export!(UnregisterAppConstrainedChangeNotification),
            hle_export!(CreateWindowExW),
            hle_export!(CreateWindowExA),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "system" fn noop(_: u8, _: *mut c_void) {}

    #[test]
    fn the_suspend_deadline_is_one_second_unless_asked_and_kept_in_bounds() {
        assert_eq!(parse_deadline(None), Duration::from_secs(1));
        assert_eq!(parse_deadline(Some("soon")), Duration::from_secs(1));
        assert_eq!(parse_deadline(Some(" 5000 ")), Duration::from_secs(5));
        assert_eq!(parse_deadline(Some("0")), Duration::from_millis(100));
        assert_eq!(parse_deadline(Some("999999")), Duration::from_secs(60));
    }

    #[test]
    fn registrations_come_and_go() {
        let (mut a, mut b) = (0, 0);
        assert_eq!(
            RegisterAppStateChangeNotification(Some(noop), std::ptr::null_mut(), &mut a),
            0
        );
        assert_eq!(
            RegisterAppStateChangeNotification(Some(noop), std::ptr::null_mut(), &mut b),
            0
        );
        UnregisterAppStateChangeNotification(a);
        let left: Vec<_> = routines().iter().map(|r| r.0).collect();
        assert_eq!(left, [b]);
    }

    #[test]
    fn constrained_registrations_come_and_go() {
        let (mut a, mut b) = (0, 0);
        assert_eq!(
            RegisterAppConstrainedChangeNotification(Some(noop), std::ptr::null_mut(), &mut a),
            0
        );
        assert_eq!(
            RegisterAppConstrainedChangeNotification(Some(noop), std::ptr::null_mut(), &mut b),
            0
        );
        assert_eq!(
            RegisterAppConstrainedChangeNotification(None, std::ptr::null_mut(), &mut a),
            ERROR_INVALID_PARAMETER
        );
        UnregisterAppConstrainedChangeNotification(a);
        let left: Vec<_> = constrained().iter().map(|r| r.0).collect();
        assert_eq!(left, [b]);
    }

    /// What `recording_routine` saw: (context, flag) per call, in order.
    static CALLS: Mutex<Vec<(usize, u8)>> = Mutex::new(Vec::new());

    extern "system" fn recording_routine(flag: u8, context: *mut c_void) {
        CALLS.lock().unwrap().push((context as usize, flag));
    }

    fn registered(list: &Mutex<Vec<Registration>>, routine: Routine, context: usize) -> Registration {
        static NEXT: AtomicUsize = AtomicUsize::new(1 << 40);
        let r = (NEXT.fetch_add(1, Ordering::Relaxed), routine, context);
        list.lock().unwrap().push(r);
        r
    }

    #[test]
    fn constrained_routines_run_before_suspend_routines() {
        let r: Routine = recording_routine;
        let constrain = [registered(&CONSTRAINED, r, 10), registered(&CONSTRAINED, r, 11)];
        let suspend = [registered(&ROUTINES, r, 20), registered(&ROUTINES, r, 21)];
        constrain_then_suspend(&constrain, &suspend);
        let calls: Vec<_> = CALLS.lock().unwrap().iter().copied().filter(|c| (10..30).contains(&c.0)).collect();
        assert_eq!(calls, [(10, 1), (11, 1), (20, 1), (21, 1)]);
        constrain.iter().for_each(|c| UnregisterAppConstrainedChangeNotification(c.0));
        suspend.iter().for_each(|s| UnregisterAppStateChangeNotification(s.0));
    }

    /// The registration `unregistering_routine` takes away.
    static VICTIM: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn unregistering_routine(flag: u8, context: *mut c_void) {
        recording_routine(flag, context);
        UnregisterAppStateChangeNotification(VICTIM.load(Ordering::Relaxed));
    }

    #[test]
    fn a_routine_unregistered_by_an_earlier_one_is_not_called() {
        let r: Routine = recording_routine;
        let first = registered(&ROUTINES, unregistering_routine, 30);
        let second = registered(&ROUTINES, r, 31);
        VICTIM.store(second.0, Ordering::Relaxed);
        constrain_then_suspend(&[], &[first, second]);
        let calls: Vec<_> = CALLS.lock().unwrap().iter().copied().filter(|c| (30..40).contains(&c.0)).collect();
        assert_eq!(calls, [(30, 1)]);
        UnregisterAppStateChangeNotification(first.0);
    }

    #[test]
    fn oversized_windows_shrink_to_the_screen() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(fit_into(&area, 3840, 2160), (1848, 1040));
        assert_eq!(fit_into(&area, 1280, 720), (1280, 720));
        assert_eq!(
            fit_into(&area, wm::CW_USEDEFAULT, 0),
            (wm::CW_USEDEFAULT, 0)
        );
    }

    #[test]
    fn configured_window_limit_fits_4k_into_1080p() {
        let area = RECT {
            left: 100,
            top: 50,
            right: 2660,
            bottom: 1490,
        };
        assert_eq!(fit_with_limit(&area, 3840, 2160, Some((1920, 1080))), (1920, 1080));
        assert_eq!(fit_with_limit(&area, 640, 480, Some((1920, 1080))), (640, 480));
        assert_eq!(fit_with_limit(&area, 3840, 2160, None), (2560, 1440));
    }

    #[test]
    fn configured_window_limit_still_respects_the_work_area() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        assert_eq!(fit_with_limit(&area, 3840, 2160, Some((2560, 1440))), (1848, 1040));
        assert_eq!(
            fit_with_limit(&area, wm::CW_USEDEFAULT, 0, Some((1920, 1080))),
            (wm::CW_USEDEFAULT, 0)
        );
    }

    #[test]
    fn configured_window_limit_preserves_non_widescreen_proportions() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        assert_eq!(fit_with_limit(&area, 1600, 1200, Some((1920, 1080))), (1440, 1080));
    }

    #[test]
    fn window_limit_requires_two_positive_dimensions() {
        assert_eq!(parse_window_limit("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_window_limit(" 1920 X 1080 "), Some((1920, 1080)));
        for bad in [
            "",
            "1920",
            "0x1080",
            "1920x0",
            "-1x1080",
            "1920x-1",
            "1920x1080x2",
            "2147483648x1080",
        ] {
            assert_eq!(parse_window_limit(bad), None, "{bad}");
        }
    }

    #[test]
    fn hooked_windows_still_reach_the_title_procedure() {
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("before"),
            0,
            0,
            0,
            10,
            10,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let mut text = [0u16; 16];
        // SAFETY: our window; the buffer holds 16 characters.
        unsafe {
            wm::SetWindowTextW(hwnd, w!("after"));
            let n = wm::GetWindowTextW(hwnd, text.as_mut_ptr(), 16);
            assert_eq!(String::from_utf16_lossy(&text[..n as usize]), "after");
            assert!(!wm::GetPropW(hwnd, TITLE_PROC).is_null());
            wm::DestroyWindow(hwnd);
        }
    }

    thread_local! {
        /// The system commands `recording` received, low four bits cleared.
        static COMMANDS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Stands in for a title's procedure: notes system commands and acts
    /// on none of them (no menu loop, no minimising).
    extern "system" fn recording(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == wm::WM_SYSCOMMAND {
            COMMANDS.with(|c| c.borrow_mut().push(wparam & 0xFFF0));
            return 0;
        }
        // SAFETY: the system's default procedure, called as the system would.
        unsafe { wm::DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    #[test]
    fn the_keyboard_menu_never_reaches_the_title() {
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("menu"),
            0,
            0,
            0,
            10,
            10,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        // SAFETY: our window, owned by this thread, so each message is
        // handled before SendMessageW returns. `recording` stands in for the
        // title's procedure and the original is put back before the window
        // is destroyed.
        unsafe {
            let title = wm::GetPropW(hwnd, TITLE_PROC);
            wm::SetPropW(hwnd, TITLE_PROC, recording as *const () as *mut c_void);
            let command = |c: u32, key: u8| {
                wm::SendMessageW(hwnd, wm::WM_SYSCOMMAND, c as usize, LPARAM::from(key))
            };
            command(wm::SC_KEYMENU, 0); // Alt or F10
            command(wm::SC_KEYMENU, b' '); // Alt+Space
            command(wm::SC_KEYMENU | 1, 0); // the low bits are the system's
            command(wm::SC_MINIMIZE, 0);
            wm::SetPropW(hwnd, TITLE_PROC, title);
            wm::DestroyWindow(hwnd);
        }
        let seen = COMMANDS.with(|c| c.borrow().clone());
        assert_eq!(seen, [wm::SC_MINIMIZE as usize]);
    }

    /// The borderless tests share [`WINDOWED`] and the monitor: one at a time.
    static BORDERLESS: Mutex<()> = Mutex::new(());

    /// Whether this session shows windows at all. A service window station has no desktop, and
    /// there `ShowWindow` leaves `IsWindowVisible` 0 for every window, a plain `STATIC` one
    /// included and with `SW_SHOW` as well as `SW_SHOWNOACTIVATE` (measured: station
    /// `Service-0x0-…`). The test below checks that Alt+Enter leaves a window shown, so where no
    /// window can be shown at all it would be measuring the session instead of our code.
    fn session_shows_windows() -> bool {
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("shown?"),
            wm::WS_OVERLAPPEDWINDOW,
            0,
            0,
            64,
            64,
            null,
            null,
            null,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return false;
        }
        // SAFETY: our window, owned by this thread.
        unsafe {
            wm::ShowWindow(hwnd, wm::SW_SHOW);
            let visible = wm::IsWindowVisible(hwnd) != 0;
            wm::DestroyWindow(hwnd);
            visible
        }
    }

    /// Alt+Enter takes a framed window borderless over its monitor and back to its frame and place; a held key's
    /// repeats and a plain Enter do not switch it.
    #[test]
    fn alt_enter_switches_borderless_and_back() {
        let _one = BORDERLESS.lock().unwrap_or_else(|e| e.into_inner());
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("borderless"),
            wm::WS_OVERLAPPEDWINDOW,
            20,
            30,
            320,
            200,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        let alt_down = 1 << 29;
        let held = alt_down | 1 << 30;
        // SAFETY: our window, owned by this thread, so each message is handled before SendMessageW returns.
        unsafe {
            let style = || wm::GetWindowLongW(hwnd, wm::GWL_STYLE) as u32;
            let rect = || {
                let mut r = RECT::default();
                wm::GetWindowRect(hwnd, &mut r);
                (r.left, r.top, r.right, r.bottom)
            };
            let before = rect();
            assert_ne!(style() & wm::WS_CAPTION, 0);
            let send = |message: u32, key: usize, lparam: isize| wm::SendMessageW(hwnd, message, key, lparam);
            send(wm::WM_KEYDOWN, 0x0D, 0);
            assert_ne!(style() & wm::WS_CAPTION, 0, "Enter alone");
            send(wm::WM_SYSKEYDOWN, 0x0D, alt_down);
            assert_eq!(style() & (wm::WS_CAPTION | wm::WS_THICKFRAME), 0);
            assert_ne!(style() & wm::WS_POPUP, 0);
            let screen = monitor_of(hwnd).unwrap();
            assert_eq!(rect(), (screen.left, screen.top, screen.right, screen.bottom));
            send(wm::WM_SYSKEYDOWN, 0x0D, held);
            assert_ne!(style() & wm::WS_POPUP, 0, "a repeat of the held key");
            send(wm::WM_SYSKEYDOWN, 0x0D, alt_down);
            assert_ne!(style() & wm::WS_CAPTION, 0);
            assert_eq!(style() & wm::WS_POPUP, 0);
            assert_eq!(rect(), before);
            wm::DestroyWindow(hwnd);
        }
    }

    /// A window made borderless before it was first shown (`LEONIDA_FULLSCREEN=1`) stays shown when Alt+Enter
    /// gives it its frame back.
    #[test]
    fn borderless_from_the_start_stays_shown_when_framed_again() {
        let _one = BORDERLESS.lock().unwrap_or_else(|e| e.into_inner());
        // Said, not silent: where the session shows no window at all, the two "stays shown" checks
        // would read 0 for a window that our code did leave shown, and the style check below still
        // says what Alt+Enter did. libtest only shows this line with `-- --nocapture`, or when the
        // test fails; the checks it explains are the only thing it changes.
        let shows = session_shows_windows();
        if !shows {
            eprintln!("this session shows no window (a service window station): only the style is checked");
        }
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("borderless from the start"),
            wm::WS_OVERLAPPEDWINDOW,
            20,
            30,
            320,
            200,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        // SAFETY: our window, owned by this thread, so each message is handled before SendMessageW returns.
        unsafe {
            assert!(set_borderless(hwnd, true));
            wm::ShowWindow(hwnd, wm::SW_SHOWNOACTIVATE);
            if shows {
                assert_ne!(wm::IsWindowVisible(hwnd), 0);
            }
            wm::SendMessageW(hwnd, wm::WM_SYSKEYDOWN, 0x0D, 1 << 29);
            let style = wm::GetWindowLongW(hwnd, wm::GWL_STYLE) as u32;
            assert_ne!(style & wm::WS_CAPTION, 0);
            if shows {
                assert_ne!(wm::IsWindowVisible(hwnd), 0, "hidden again by the style it had before it was shown");
            }
            wm::DestroyWindow(hwnd);
        }
    }

    /// A framed window of the class STATIC at `(x, y)`, made through the hooked `CreateWindowExW`.
    fn framed(x: i32, y: i32) -> HWND {
        let null = std::ptr::null_mut();
        let hwnd = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("borderless"),
            wm::WS_OVERLAPPEDWINDOW,
            x,
            y,
            320,
            200,
            null,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());
        hwnd
    }

    fn rect_of(hwnd: HWND) -> (i32, i32, i32, i32) {
        let mut r = RECT::default();
        // SAFETY: a plain query of our window.
        unsafe { wm::GetWindowRect(hwnd, &mut r) };
        (r.left, r.top, r.right, r.bottom)
    }

    /// Two windows switched in the order A, B, B, A each come back to their own frame and place.
    #[test]
    fn two_windows_keep_their_own_places() {
        let _one = BORDERLESS.lock().unwrap_or_else(|e| e.into_inner());
        let (a, b) = (framed(30, 40), framed(90, 120));
        let (was_a, was_b) = (rect_of(a), rect_of(b));
        assert_ne!(was_a, was_b);
        // SAFETY: our windows, owned by this thread, so each message is handled before SendMessageW returns.
        unsafe {
            for hwnd in [a, b, b, a] {
                wm::SendMessageW(hwnd, wm::WM_SYSKEYDOWN, 0x0D, 1 << 29);
            }
            for (hwnd, was) in [(a, was_a), (b, was_b)] {
                assert_eq!(rect_of(hwnd), was);
                assert_ne!(wm::GetWindowLongW(hwnd, wm::GWL_STYLE) as u32 & wm::WS_CAPTION, 0);
                assert!(!is_borderless(hwnd));
            }
            wm::DestroyWindow(a);
            wm::DestroyWindow(b);
        }
    }

    /// The primary display: the number Windows gives it (the digits its device name ends in) and its work area.
    fn primary_display() -> (u32, RECT) {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFOEXW, MonitorFromPoint,
        };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: plain queries; `info` has its size set.
        unsafe {
            let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            assert_ne!(GetMonitorInfoW(monitor, (&raw mut info).cast()), 0);
        }
        let name = String::from_utf16_lossy(&info.szDevice);
        let name = name.trim_end_matches('\0');
        let digits = &name[name.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |at| at + 1)..];
        (digits.parse().expect("a display's device name ends in its number"), info.monitorInfo.rcWork)
    }

    /// A framed window made at `(20, 30)` with `LEONIDA_MONITOR` set to `value`, and its place; the variable is
    /// as it was once the window is made, also when making it panics. Under [`BORDERLESS`], as the other tests
    /// that look at a window's place.
    fn framed_with_monitor(value: &str) -> (i32, i32, i32, i32) {
        struct Restore(Option<std::ffi::OsString>);
        impl Drop for Restore {
            fn drop(&mut self) {
                // SAFETY: as where it is set, below.
                unsafe {
                    match self.0.take() {
                        Some(was) => std::env::set_var("LEONIDA_MONITOR", was),
                        None => std::env::remove_var("LEONIDA_MONITOR"),
                    }
                }
            }
        }
        let restore = Restore(std::env::var_os("LEONIDA_MONITOR"));
        // SAFETY: on Windows the environment is read and written through the system's own calls under std's lock,
        // so a test on another thread that makes a window meanwhile reads a whole value. The tests that check
        // where their window is hold `BORDERLESS`, as the caller does; the others do not look at the place.
        unsafe { std::env::set_var("LEONIDA_MONITOR", value) };
        let hwnd = framed(20, 30);
        drop(restore);
        let rect = rect_of(hwnd);
        // SAFETY: our window.
        unsafe { wm::DestroyWindow(hwnd) };
        rect
    }

    /// `LEONIDA_MONITOR=<n>` opens a top-level window centred on the work area of the display Windows numbers `n`,
    /// at the size the title asks for when it fits there.
    #[test]
    fn a_window_opens_centred_on_the_display_asked_for() {
        let _one = BORDERLESS.lock().unwrap_or_else(|e| e.into_inner());
        let (number, work) = primary_display();
        let left = work.left + (work.right - work.left - 320) / 2;
        let top = work.top + (work.bottom - work.top - 200) / 2;
        for value in [number.to_string(), format!(" {number} ")] {
            assert_eq!(framed_with_monitor(&value), (left, top, left + 320, top + 200), "{value:?}");
        }
    }

    /// A display that is not connected, and a value that is no display number, leave the window where the title
    /// asks for it.
    #[test]
    fn a_window_stays_where_asked_without_a_display_to_open_on() {
        let _one = BORDERLESS.lock().unwrap_or_else(|e| e.into_inner());
        for value in ["4000000000", "4294967296", "0", "-1", "two", " ", ""] {
            assert_eq!(framed_with_monitor(value), (20, 30, 340, 230), "{value:?}");
        }
    }

    /// Alt+Enter leaves a child window as it was: its place, its style and the key itself, which goes on to it.
    #[test]
    fn a_child_window_is_left_alone() {
        let _one = BORDERLESS.lock().unwrap_or_else(|e| e.into_inner());
        let parent = framed(30, 40);
        let null = std::ptr::null_mut();
        let child = CreateWindowExW(
            0,
            w!("STATIC"),
            w!("child"),
            wm::WS_CHILD | wm::WS_BORDER,
            20,
            30,
            160,
            100,
            parent,
            null,
            null,
            std::ptr::null(),
        );
        assert!(!child.is_null());
        // SAFETY: our windows, owned by this thread, so each message is handled before SendMessageW returns.
        unsafe {
            let (rect, style) = (rect_of(child), wm::GetWindowLongW(child, wm::GWL_STYLE));
            wm::SendMessageW(child, wm::WM_SYSKEYDOWN, 0x0D, 1 << 29);
            assert_eq!(rect_of(child), rect);
            assert_eq!(wm::GetWindowLongW(child, wm::GWL_STYLE), style);
            assert!(!is_borderless(child));
            assert!(!set_borderless(child, true));
            wm::DestroyWindow(parent);
        }
    }

    /// How many WM_SYSKEYDOWN messages reached [`counting`].
    static SYSKEYS: AtomicUsize = AtomicUsize::new(0);

    /// A title procedure that counts the WM_SYSKEYDOWN messages it is given.
    extern "system" fn counting(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if message == wm::WM_SYSKEYDOWN {
            SYSKEYS.fetch_add(1, Ordering::SeqCst);
        }
        // SAFETY: the default procedure, for a window of this thread.
        unsafe { wm::DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    /// Neither Alt+Enter nor the repeats of the held key reach the title's own procedure.
    #[test]
    fn a_held_alt_enter_does_not_reach_the_title() {
        let _one = BORDERLESS.lock().unwrap_or_else(|e| e.into_inner());
        let hwnd = framed(30, 40);
        // SAFETY: our window, owned by this thread; the title's procedure `hook` stored is swapped for `counting`.
        unsafe {
            wm::SetPropW(hwnd, TITLE_PROC, counting as *const () as *mut c_void);
            SYSKEYS.store(0, Ordering::SeqCst);
            wm::SendMessageW(hwnd, wm::WM_SYSKEYDOWN, 0x0D, 1 << 29);
            for _ in 0..3 {
                wm::SendMessageW(hwnd, wm::WM_SYSKEYDOWN, 0x0D, 1 << 29 | 1 << 30);
            }
            assert_eq!(SYSKEYS.load(Ordering::SeqCst), 0);
            assert!(is_borderless(hwnd), "the repeats do not switch it back");
            wm::SendMessageW(hwnd, wm::WM_SYSKEYDOWN, 0x41, 1 << 29);
            assert_eq!(SYSKEYS.load(Ordering::SeqCst), 1, "another Alt key still goes on");
            wm::DestroyWindow(hwnd);
            assert!(!is_borderless(hwnd), "forgotten with the window");
        }
    }

    #[test]
    fn the_ime_stays_attached_unless_asked() {
        assert!(!ime_detach_asked(None));
        assert!(!ime_detach_asked(Some("")));
        assert!(!ime_detach_asked(Some(" 0 ")));
        assert!(ime_detach_asked(Some("1")));
    }
}
