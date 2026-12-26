//! How a game the player stops is ended: asked first, as the cross of its window asks it. leonida.exe then lets the title
//! suspend, finishes the save being written, and keeps the pipelines made since its start; a process ended from outside
//! does none of it. A game that has no window yet, or whose window answers nobody, is ended at once.

use std::time::Duration;

/// How long a game that was asked may take. leonida.exe gives the title's suspend a second, a save under way three and
/// its list of pipelines two; the rest is for writing the pipelines on a slow drive.
pub const CLOSES_WITHIN: Duration = Duration::from_secs(10);

/// Whether a window of the game is the one to ask: one that is shown, and none of leonida.exe's own tool windows, which
/// have nothing to close.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_the_games(shown: bool, extended_style: u32) -> bool {
    const TOOL_WINDOW: u32 = 0x80; // WS_EX_TOOLWINDOW
    shown && extended_style & TOOL_WINDOW == 0
}

/// Asks the game in `process` to close. False: there is nothing to ask, and it has to be ended.
#[cfg(windows)]
pub fn ask(process: u32) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW, IsHungAppWindow, IsWindowVisible};
    let mut asked = false;
    for window in windows_of(process) {
        // SAFETY: plain queries on a window handle; one that is gone by now gives no window's answers.
        let (shown, style, hung) = unsafe {
            (IsWindowVisible(window).as_bool(), GetWindowLongW(window, GWL_EXSTYLE) as u32, IsHungAppWindow(window).as_bool())
        };
        // (A window that takes no message would only make the player wait.)
        if is_the_games(shown, style) && !hung {
            asked |= post_close(window);
        }
    }
    asked
}

/// Under Proton the game's window is Wine's, and nothing here can ask it.
#[cfg(not(windows))]
pub fn ask(_process: u32) -> bool {
    false
}

#[cfg(windows)]
fn post_close(window: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE},
    };
    // SAFETY: a message without pointers, which nobody waits for.
    unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// The top-level windows of a process.
#[cfg(windows)]
fn windows_of(process: u32) -> Vec<windows::Win32::Foundation::HWND> {
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM},
            UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId},
        },
        core::BOOL,
    };
    struct Search {
        process: u32,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the one below, which outlives the enumeration and is used by nobody else meanwhile.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut owner = 0;
        // SAFETY: a plain query with a place for its answer.
        unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
        if owner == search.process {
            search.found.push(window);
        }
        true.into()
    }
    let mut search = Search { process, found: Vec::new() };
    // SAFETY: `look` runs only during this call.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    search.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_that_is_shown_and_no_tool_is_the_games() {
        assert!(is_the_games(true, 0));
        assert!(is_the_games(true, 0x0004_0000));
        assert!(!is_the_games(false, 0));
        assert!(!is_the_games(true, 0x80 | 0x0008_0000));
    }

    /// A window that is never shown, so that nothing appears on the screen of whoever runs the tests.
    #[cfg(windows)]
    #[test]
    fn a_window_is_found_by_its_process_and_told_to_close() {
        use windows::{
            Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, WINDOW_EX_STYLE, WM_CLOSE, WS_POPUP,
            },
            core::w,
        };
        // SAFETY: a window of a system class, made, read and destroyed on this thread.
        unsafe {
            let window =
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();
            assert!(windows_of(std::process::id()).contains(&window));
            assert!(!windows_of(0).contains(&window));
            assert!(post_close(window));
            let mut message = MSG::default();
            assert!(PeekMessageW(&mut message, Some(window), WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool());
            DestroyWindow(window).unwrap();
        }
        assert!(!ask(std::process::id()), "it has no window that is shown");
    }
}
