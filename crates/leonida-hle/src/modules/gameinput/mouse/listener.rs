//! The mouse's raw motion taken as it comes, on a thread of its own (`LEONIDA_MOUSE_THREAD`, on; `0`: by the game's
//! window, as before).
//!
//! The title empties its window once a frame, on its render thread, as that thread begins a frame; it asks for its look
//! camera once a frame too, on its update thread, and the two go on beside each other. The raw motion sent to the window
//! waits there for the first, so that an ask of the camera finds one frame's motion, none, or two frames' as the moments
//! fall: at even frames the view stops for one and turns twice as far in the next (`crate::mousehook::steps` counts
//! them). Here a window nobody sees takes the reports as they come, and an ask of the camera finds the motion there was
//! until then.
//!
//! Windows sends that window the mouse's motion in other programs too (`RIDEV_INPUTSINK`): it counts only while the
//! game's window is the one in front, has the mouse captured, and no menu or map of the title's takes it.
//!
//! What the game's window did at each report, but for the motion, it still does: it lets the mouse go for a menu and the
//! map and takes it back after, on the thread that owns it. It is told that the mouse moved by a message of ours
//! ([`MOVED`]), one at a time.
//!
//! The buttons, the wheel and the pointer's own moves go to the game's window as ever.
//!
//! From other ports, see docs/credits.md.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

/// Posted to the game's window when the mouse moved. (`WM_APP + 0x4C` and `+ 0x4D` are `leonida_gpu::host`'s.)
pub(super) const MOVED: u32 = wm::WM_APP + 0x4E;
/// Its `wparam` when the mouse did not move but the pointer over the window may have to go ([`pointer_due`]).
pub(super) const POINTER_DUE: usize = 1;
/// One not answered in this long is not waited for: another may go out.
const LOST_MS: u64 = 250;
/// How long the start may wait for the thread's window.
const START: Duration = Duration::from_millis(500);

/// The window that takes the reports (0: none yet).
static WINDOW: AtomicUsize = AtomicUsize::new(0);
/// When the [`MOVED`] under way was posted (milliseconds of the system's clock; 0: none is).
static TOLD_AT: AtomicU64 = AtomicU64::new(0);

/// The window that takes the mouse's reports, its thread started at the first call; 0 where `LEONIDA_MOUSE_THREAD` is
/// off or the thread could not start.
pub(super) fn window() -> usize {
    static STARTED: OnceLock<usize> = OnceLock::new();
    *STARTED.get_or_init(|| {
        if !leonida_core::switch::on_by_default("LEONIDA_MOUSE_THREAD") {
            tracing::info!("mouse: its motion comes with the game's window's messages, once a frame (LEONIDA_MOUSE_THREAD=0)");
            return 0;
        }
        let (made, window) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new().name("leonida-mouse".into()).spawn(move || listen(&made));
        let window = thread.ok().and_then(|_| window.recv_timeout(START).ok()).unwrap_or(0);
        if window == 0 {
            tracing::warn!("mouse: no thread of its own could start; its motion comes with the game's window's messages, once a frame");
        } else {
            WINDOW.store(window, Ordering::Release);
            tracing::info!("mouse: its motion is taken as it comes, on a thread of its own (LEONIDA_MOUSE_THREAD=0: once a frame, with the game's window's messages)");
        }
        window
    })
}

/// Whether `hwnd` is the window that takes the reports.
pub(super) fn is(hwnd: usize) -> bool {
    hwnd != 0 && WINDOW.load(Ordering::Acquire) == hwnd
}

/// The game's window has the [`MOVED`] posted last.
pub(super) fn heard() {
    TOLD_AT.store(0, Ordering::Release);
}

/// A menu that had the mouse has closed, or its player took up a gamepad: the game's window is told so at once, with the
/// word it gets for a move. The pointer would else stay over the picture until the mouse moves, which on a gamepad is
/// never.
pub(super) fn pointer_due() {
    let game = super::raw_input_hwnd();
    if game != 0 && super::os_is_foreground(game as HWND) {
        // SAFETY: a post to a window's handle; one gone by now only fails.
        unsafe { wm::PostMessageW(game as HWND, MOVED, POINTER_DUE, 0) };
    }
}

/// Whether another [`MOVED`] goes out at `now`, the last posted at `at` and not answered yet (0: it is).
fn tells(at: u64, now: u64) -> bool {
    at == 0 || now.saturating_sub(at) > LOST_MS
}

fn listen(made: &std::sync::mpsc::SyncSender<usize>) {
    let class: Vec<u16> = "LeonidaMouse\0".encode_utf16().collect();
    // SAFETY: a class and a message-only window of this thread; the name ends in NUL and outlives the calls. A class that
    // is not registered leaves the window unmade.
    let hwnd = unsafe {
        // Ahead of the threads of a frame: a report that waits for one of them is what this thread is here against, and
        // it has next to nothing to do.
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let instance = GetModuleHandleW(std::ptr::null());
        let class_of_it = wm::WNDCLASSEXW {
            cbSize: size_of::<wm::WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        wm::RegisterClassExW(&class_of_it);
        wm::CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            wm::HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if made.send(hwnd as usize).is_err() || hwnd.is_null() {
        return;
    }
    // SAFETY: the plain message loop of this thread's window.
    unsafe {
        let mut message: wm::MSG = std::mem::zeroed();
        while wm::GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            wm::DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    if message == wm::WM_INPUT {
        report(lparam);
    }
    // SAFETY: the default handling, which frees the report.
    unsafe { wm::DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// One report of a mouse, `lparam` of its `WM_INPUT`.
fn report(lparam: isize) {
    let game = super::raw_input_hwnd();
    if game == 0 || !super::os_is_foreground(game as HWND) {
        return;
    }
    if super::owns_capture(game) && !super::held_by_a_menu() {
        super::take_raw_motion(lparam);
    } else if super::held_by_a_menu() && super::mnk_enabled() {
        super::moved_over_a_menu(lparam);
    }
    // SAFETY: a plain query.
    let now = unsafe { GetTickCount64() };
    if !tells(TOLD_AT.load(Ordering::Acquire), now) {
        return;
    }
    TOLD_AT.store(now, Ordering::Release);
    // SAFETY: a post to a window's handle; one gone by now only fails.
    if unsafe { wm::PostMessageW(game as HWND, MOVED, 0, 0) } == 0 {
        heard();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn the_window_is_told_once_until_it_hears_and_again_if_it_does_not() {
        assert!(tells(0, 5_000));
        assert!(!tells(5_000, 5_000) && !tells(5_000, 5_000 + LOST_MS));
        assert!(tells(5_000, 5_001 + LOST_MS));
    }
}
