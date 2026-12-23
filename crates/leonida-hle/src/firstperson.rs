//! The title's first-person view, which no control of its reaches
//! (`leonida_game::hooks::FirstPerson`): the settings' `first_person`, its
//! row of the menu, or F7 (`first_person_key` in controls.ini).
//!
//! The title's own test for that view is true when its view mode is 2; its
//! camera selector then picks the first-person camera. While the option is
//! on, the mode is kept at 2 from the selector's entry ([`selecting`]),
//! which runs on the title's camera thread; switched off, the value found
//! there is put back. A short black cut, as when the title changes view.
//! The hook: `apps/leonida` `hooks.rs` `first_person`.
//!
//! How wide it sees is another option, `first_person_fov` ([`fov`]), whose
//! hook is `apps/leonida` `first_person_fov.rs`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const FIRST_PERSON: u32 = 2;

static ON: AtomicBool = AtomicBool::new(false);
/// The mode is ours, and what the title's was.
static HELD: AtomicBool = AtomicBool::new(false);
static SAVED: AtomicU32 = AtomicU32::new(0);

/// The option's value (`crate::settings`).
pub fn set(on: bool) {
    ON.store(on, Ordering::Release);
}

pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// The field of view asked for, a float's bits; 0 for the title's own.
static FOV: AtomicU32 = AtomicU32::new(0);

/// The `first_person_fov` option's value: degrees, or none for the title's own.
pub fn set_fov(degrees: Option<f64>) {
    FOV.store(degrees.map_or(0, |d| (d as f32).to_bits()), Ordering::Release);
}

/// How many degrees across a 16:9 picture the first-person view is to see.
pub fn fov() -> Option<f32> {
    Some(FOV.load(Ordering::Acquire)).filter(|&bits| bits != 0).map(f32::from_bits)
}

/// At the entry of the title's camera selector: the view mode at `mode`
/// is made first person while the option is on, and the title's own again
/// once it is off.
///
/// # Safety
/// `mode` is the title's view mode, readable and writable, on the thread
/// that selects the camera.
pub unsafe fn selecting(mode: *mut u32) {
    // SAFETY: the caller's view mode.
    let now = unsafe { mode.read_unaligned() };
    if on() {
        if now != FIRST_PERSON {
            if !HELD.swap(true, Ordering::Relaxed) {
                SAVED.store(now, Ordering::Relaxed);
            }
            // SAFETY: as above.
            unsafe { mode.write_unaligned(FIRST_PERSON) };
        }
    } else if HELD.swap(false, Ordering::Relaxed) {
        // SAFETY: as above.
        unsafe { mode.write_unaligned(SAVED.load(Ordering::Relaxed)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_of_view_is_the_title_s_until_one_is_asked_for() {
        assert_eq!(fov(), None);
        set_fov(Some(95.0));
        assert_eq!(fov(), Some(95.0));
        set_fov(None);
        assert_eq!(fov(), None);
    }

    #[test]
    fn holds_first_person_and_gives_the_titles_mode_back() {
        let mut mode = 1u32;
        // SAFETY: a u32 of the test's own.
        let mut select = || unsafe {
            selecting(&mut mode);
            mode
        };
        assert_eq!(select(), 1);
        set(true);
        assert_eq!(select(), FIRST_PERSON);
        // Held: a second look does not take 2 for the title's mode.
        assert_eq!(select(), FIRST_PERSON);
        set(false);
        assert_eq!(select(), 1);
        assert_eq!(select(), 1);
    }
}
