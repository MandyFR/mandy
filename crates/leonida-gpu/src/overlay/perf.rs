//! F3's sizes, in the upper left corner of the output: small (the fps pill,
//! [`super::pill`]: the rate, the upscaler and frame generation, pipelines
//! compiling), medium (the full panel, [`super::panel`]) and off. The pill
//! shows from the start; F3 goes to the panel, then off, then the pill again.
//! The settings menu, in the middle, shows beside it.
//!
//! Off, a present reads one atomic here (and, at most every 50 ms, F3:
//! [`poll_key`]). Shown, each of the title's frames at the host's present
//! goes to the size's own record ([`frame`]), which gathers its numbers twice
//! a second for a thread of its own that paints them.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// The size: off, small or medium.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Off = 0,
    Small = 1,
    Medium = 2,
}

impl Size {
    pub fn of(n: u32) -> Size {
        match n % 3 {
            1 => Size::Small,
            2 => Size::Medium,
            _ => Size::Off,
        }
    }
}

/// The size at the start: the pill.
const START: Size = Size::Small;

/// Presses of F3 so far, from [`START`] (the size is this modulo 3,
/// [`Size::of`]).
static TOGGLES: AtomicU32 = AtomicU32::new(START as u32);

/// Held while the size changes, so that the size's record and the corner
/// change with it together.
static CHANGING: Mutex<()> = Mutex::new(());

/// The size now.
pub fn size() -> Size {
    Size::of(TOGGLES.load(Ordering::Acquire))
}

/// Whether F3 is held, as last seen.
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// F3 seen held or not (by the title's input or by [`poll_key`]): a press shows the next size.
pub fn key(held: bool) {
    if HELD.swap(held, Ordering::AcqRel) != held && held {
        toggle();
    }
}

/// F3 read while the game's window has the focus, at most every [`POLL_EVERY_MS`]: the title does not
/// poll its input at every moment (at the start, while it loads), and a press then was lost. (A
/// press is held for longer than that, and the queries are system calls: not made at each present.)
fn poll_key() {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
        + 1;
    let last = LAST.load(Ordering::Relaxed);
    if last != 0 && now - last < POLL_EVERY_MS {
        return;
    }
    LAST.store(now, Ordering::Relaxed);
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0u32;
    // SAFETY: plain queries of the foreground window and the key's state.
    let ours = unsafe {
        let window = GetForegroundWindow();
        !window.is_invalid()
            && GetWindowThreadProcessId(window, Some(&mut pid)) != 0
            && pid == std::process::id()
    };
    if ours {
        // SAFETY: as above.
        key(unsafe { GetAsyncKeyState(0x72) } as u16 & 0x8000 != 0);
    }
}

/// The time between two readings of F3 by [`poll_key`].
const POLL_EVERY_MS: u64 = 50;

/// The next size: medium after small, off, and small again.
pub fn toggle() {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    let now = Size::of(TOGGLES.fetch_add(1, Ordering::AcqRel).wrapping_add(1));
    sized(now);
}

/// The size changed to `size`: the record of the size left lets its painter
/// go, and its picture leaves the corner (the next size's comes with its
/// first numbers).
fn sized(size: Size) {
    super::pill::sized(size);
    super::panel::sized(size);
    super::hide_corner();
}

/// Frames shown for each of the title's while frame generation runs (0: off).
pub(super) fn generation() -> u32 {
    if crate::xefg::presents() {
        return crate::xefg::shown_each().map_or(0, |(_, n)| n);
    }
    if crate::dlssfg::left_to_amd() {
        return crate::fsrsc::shown_each();
    }
    if crate::dlssfg::left_to_streamline() {
        let n = crate::slfg::shown_per_frame();
        return if n > 1 { n } else { 0 };
    }
    crate::dlssfg::running().map_or(0, |_| crate::dlssfg::generated_each() + 1)
}

/// One of the title's frames reached the host's present (on either path);
/// `line`: the frame line is due right behind this call, and takes some of
/// the counters the panel reads back to 0; `report`: the logged report comes
/// with it, and takes the diagnostics' counters back too.
pub(crate) fn frame(line: bool, report: bool) {
    poll_key();
    match size() {
        Size::Off => {}
        Size::Small => super::pill::frame(),
        Size::Medium => super::panel::frame(line, report),
    }
}

#[cfg(test)]
mod tests {
    use super::Size;

    #[test]
    fn f3_goes_from_the_pill_to_the_panel_then_off() {
        assert_eq!(super::START, Size::Small, "the pill shows from the start");
        assert_eq!(Size::of(Size::Small as u32 + 1), Size::Medium);
        assert_eq!(Size::of(Size::Small as u32 + 2), Size::Off);
        assert_eq!(Size::of(Size::Small as u32 + 3), Size::Small);
    }
}
