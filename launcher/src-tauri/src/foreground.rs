//! Whether the launcher's window is the foreground window, as Windows says it: the starting focus of the motion budget
//! and the session clock. Tauri's `isFocused()` reads tao's own window flag, which can disagree with where the focus is
//! (wry moves it into WebView2), and a launcher started from a background process never gets a focus event at all.

/// Whether the foreground window is ours: our window itself, or a window whose root owner is ours (a file dialog it
/// opened). Window handles as integers; 0 is no window.
pub fn owns_foreground(own: isize, foreground: isize, foreground_root_owner: isize) -> bool {
    own != 0 && (foreground == own || foreground_root_owner == own)
}

/// Asks Windows for the foreground window and its root owner, and compares them with `window`.
#[cfg(windows)]
pub fn is_foreground(window: &tauri::WebviewWindow) -> Result<bool, String> {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor, GetForegroundWindow};
    let own = window.hwnd().map_err(|e| e.to_string())?;
    // SAFETY: plain queries on window handles; a null handle gives a null answer.
    let (foreground, root_owner) = unsafe {
        let foreground = GetForegroundWindow();
        (foreground, GetAncestor(foreground, GA_ROOTOWNER))
    };
    Ok(owns_foreground(own.0 as isize, foreground.0 as isize, root_owner.0 as isize))
}

/// Elsewhere there is no foreground window to ask: the front end falls back to Tauri's `isFocused()`.
#[cfg(not(windows))]
pub fn is_foreground(_window: &tauri::WebviewWindow) -> Result<bool, String> {
    Err("the foreground window is only known on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::owns_foreground;

    const OURS: isize = 0x1234;
    const OTHER_APP: isize = 0x5678;

    #[test]
    fn our_own_window_in_front_is_ours() {
        assert!(owns_foreground(OURS, OURS, OURS));
    }

    #[test]
    fn a_window_we_own_in_front_is_ours() {
        // A file dialog: its root owner is our window.
        assert!(owns_foreground(OURS, 0x9abc, OURS));
    }

    #[test]
    fn another_app_in_front_is_not_ours() {
        assert!(!owns_foreground(OURS, OTHER_APP, OTHER_APP));
    }

    #[test]
    fn no_foreground_window_is_not_ours() {
        assert!(!owns_foreground(OURS, 0, 0));
    }

    #[test]
    fn without_a_window_of_our_own_nothing_is_ours() {
        assert!(!owns_foreground(0, 0, 0));
        assert!(!owns_foreground(0, OTHER_APP, 0));
    }
}
