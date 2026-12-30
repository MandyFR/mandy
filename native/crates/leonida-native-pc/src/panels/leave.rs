//! What the player is asked when « Save & quit » in the game's pause menu is confirmed (`leonida-native-usual`, `quit.rs`): its keys, pads and mouse, and its
//! picture, which is the settings menu's.
use std::sync::Mutex;
use std::time::Instant;

use leonida_native_input::pad::{A, B, DOWN, LEFT, RIGHT, UP};
use leonida_native_menu::shown::{Layout, hit};
use leonida_native_menu::Painter;
use leonida_native_usual::settings::{self as question, menu};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_MOUSEMOVE};

use super::{Pane, f1, lock};

/// Every key, button and move of the mouse is the question's now.
pub(super) fn takes_all() -> bool {
    question::takes_input()
}

/// The keys it knows; a pad's buttons for the same.
const KEYS: [(u8, u32); 6] = [(0x26, menu::UP), (0x28, menu::DOWN), (0x25, menu::LEFT), (0x27, menu::RIGHT), (0x0D, menu::CONFIRM), (0x1B, menu::BACK)];
const BUTTONS: [(u32, u32); 6] = [(UP, menu::UP), (DOWN, menu::DOWN), (LEFT, menu::LEFT), (RIGHT, menu::RIGHT), (A, menu::CONFIRM), (B, menu::BACK)];

/// Its turn: what is held is looked at here, for the press that confirmed the row is still held when the question comes, and no answer to it.
pub(super) fn poll(now: Instant) {
    let ours = || {
        let mut process = 0;
        // SAFETY: plain questions about windows.
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
            process == GetCurrentProcessId()
        }
    };
    let keys: Vec<u8> = if ours() {
        // SAFETY: a plain question about a key.
        KEYS.iter().map(|key| key.0).filter(|&key| unsafe { GetAsyncKeyState(key.into()) } < 0).collect()
    } else {
        Vec::new()
    };
    let buttons = f1::held(&leonida_native_input::pads_now());
    let by = |of: &[(u32, u32)], down: u32| of.iter().filter(|(button, _)| down & button != 0).fold(0, |all, (_, act)| all | act);
    let of_keys = KEYS.iter().filter(|(key, _)| keys.contains(key)).fold(0, |all, (_, act)| all | act);
    let of_pads = by(&BUTTONS, buttons);
    question::poll(of_keys | of_pads, of_pads != 0, buttons, &keys, now);
}

/// Where it was painted last, and its parts.
static LAID: Mutex<Option<([u32; 2], Layout)>> = Mutex::new(None);

pub(super) fn pointer(window: HWND, message: u32, _wparam: usize, lparam: isize) {
    let act = match message {
        WM_MOUSEMOVE => menu::MouseAct::Move,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => menu::MouseAct::Click,
        _ => return,
    };
    let at = f1::place(window, lparam);
    let on = lock(&LAID).as_ref().and_then(|([x, y], laid)| hit(laid, at[0] - *x as f32, at[1] - *y as f32));
    question::mouse(act, on);
}

/// The question as the panels' thread has painted it.
#[derive(Default)]
pub(super) struct Shown {
    painter: Painter,
    last: (u64, [u32; 2]),
}

impl Shown {
    /// Its picture, if that is another than before; `Some(None)`: there is none now.
    pub(super) fn paint(&mut self, picture: [u32; 2]) -> Option<Option<Pane>> {
        let now = (question::version(), picture);
        if std::mem::replace(&mut self.last, now) == now || now.0 == 0 {
            return None;
        }
        let painted = question::shown().and_then(|view| self.painter.menu(&view, picture, f1::times()));
        if painted.is_none() {
            self.painter.closed();
        }
        *lock(&LAID) = painted.as_ref().map(|p| (p.at, p.laid.clone()));
        Some(painted.map(Pane::from))
    }
}
