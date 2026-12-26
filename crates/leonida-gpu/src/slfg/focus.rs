//! DLSS frame generation beside another active window. Streamline's `sl.common` asks Windows which window has the
//! focus and generates nothing while it is not the title's: a game left visible on a second monitor, or played with a
//! gamepad beside a browser, went back to its rendered frames. Its own import of `GetForegroundWindow` answers the
//! title's window while frame generation presents into it and it can be seen; for anyone else, and for a window that is
//! minimized or hidden, the answer is Windows' own. Nothing takes the focus, and the title's input goes by Windows.
//!
//! `LEONIDA_FG_UNFOCUSED=0`: as Streamline does by itself.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsIconic, IsWindowVisible};
use windows::core::{PCWSTR, w};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};

/// The window frame generation presents into; 0 while it does not.
static SHOWN_IN: AtomicUsize = AtomicUsize::new(0);
static ANSWERED: AtomicBool = AtomicBool::new(false);

fn asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_FG_UNFOCUSED"))
}

/// Frame generation presents into `hwnd` (`on`), or no longer does.
pub(super) fn presents(hwnd: HWND, on: bool) {
    SHOWN_IN.store(if on { hwnd.0 as usize } else { 0 }, Relaxed);
}

/// Whether Streamline is answered with the title's window: without the focus it generates all the same.
pub(super) fn answers() -> bool {
    ANSWERED.load(Relaxed)
}

/// The window Streamline is told of: the title's while it can be seen (`seen`), else the one with the focus.
fn told(shown_in: usize, seen: impl Fn(HWND) -> bool, foreground: HWND) -> HWND {
    let ours = HWND(shown_in as *mut _);
    if shown_in != 0 && foreground != ours && seen(ours) { ours } else { foreground }
}

unsafe extern "system" fn foreground_window() -> HWND {
    // SAFETY: plain queries; a window that is gone is neither.
    unsafe { told(SHOWN_IN.load(Relaxed), |h| IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool(), GetForegroundWindow()) }
}

/// The slot of the import address table of the module at `base` that holds `function`.
///
/// # Safety
/// `base` is a loaded PE32+ image.
unsafe fn slot_of(base: usize, function: usize) -> Option<*mut usize> {
    // SAFETY: the headers of a loaded image, and the table they give the place and size of (data directory 12).
    unsafe {
        let headers = base + (base as *const u8).add(0x3c).cast::<u32>().read_unaligned() as usize;
        let directory = (headers + 24 + 112 + 12 * 8) as *const u32;
        let (at, size) = (directory.read_unaligned() as usize, directory.add(1).read_unaligned() as usize);
        if at == 0 {
            return None;
        }
        (0..size / size_of::<usize>()).map(|i| ((base + at) as *mut usize).add(i)).find(|slot| slot.read() == function)
    }
}

/// Points `module`'s import of `GetForegroundWindow` at ours. False where it has none that is Windows' own.
fn answer_in(module: PCWSTR) -> bool {
    // SAFETY: modules of this process by name, no reference taken; Streamline keeps its plugins loaded. The slot is
    // aligned and mapped, writable until its page is protected again.
    unsafe {
        let (base, user32) = (GetModuleHandleW(module.0), GetModuleHandleW(w!("user32.dll").0));
        if base.is_null() || user32.is_null() {
            return false;
        }
        let Some(windows) = GetProcAddress(user32, c"GetForegroundWindow".as_ptr().cast()) else { return false };
        let windows = windows as usize;
        let Some(slot) = slot_of(base as usize, windows) else { return false };
        let mut before = 0;
        if VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &mut before) == 0 {
            return false;
        }
        let ours = foreground_window as *const () as usize;
        let done = AtomicUsize::from_ptr(slot).compare_exchange(windows, ours, SeqCst, SeqCst).is_ok();
        VirtualProtect(slot.cast(), size_of::<usize>(), before, &mut before);
        done
    }
}

/// Once Streamline has started, its plugins loaded.
pub(super) fn install() {
    if !asked() {
        return;
    }
    let done = answer_in(w!("sl.common.dll"));
    ANSWERED.store(done, Relaxed);
    if done {
        tracing::info!("Streamline: DLSS frame generation goes on beside another active window (LEONIDA_FG_UNFOCUSED=0: only with the focus)");
    } else {
        tracing::info!("Streamline: its question about the focus was not found; DLSS frame generation needs the focus");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamline_is_told_of_the_title_s_window_only_while_it_can_be_seen() {
        let (ours, other) = (HWND(8 as *mut _), HWND(16 as *mut _));
        assert_eq!(told(8, |_| true, other), ours);
        assert_eq!(told(8, |_| true, HWND::default()), ours);
        assert_eq!(told(8, |_| true, ours), ours);
        // Minimized or hidden, or frame generation off: Windows' answer.
        assert_eq!(told(8, |_| false, other), other);
        assert_eq!(told(0, |_| true, other), other);
    }

    #[test]
    fn an_import_that_is_not_there_is_left() {
        // SAFETY: this test's own executable.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        assert_eq!(unsafe { slot_of(base, 1) }, None);
        assert!(!answer_in(w!("no such module.dll")));
    }
}
