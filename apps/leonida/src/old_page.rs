//! A page of the title's menus that moved to another screen forgets the animation it had on the last one
//! (`LEONIDA_OLD_PAGE`).
//!
//! As a page comes in or goes out, the title first asks whether the page's last animation still plays, to stop it. It keeps
//! that animation as a number and the address of its screen's animations. The page may be on another screen by then and the
//! old one gone: the question reads memory that is no longer the screen's, and the game ends there.
//!
//! If the address kept is not the one of the screen the page is on, both are set first to what the title has for no
//! animation. Its own function then runs as it is.
//!
//! On by default. `LEONIDA_OLD_PAGE=0` (or `off`) leaves the title's code.
// Adapted: see native/NOTICE.md.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The title's function that shows a page.
const PLAY: (usize, Code) = (0x2A2_ECF0, Code::new(214, 0xa8d5_fb9c_216b_3317));
/// Its two calls: for the page that comes in, and for the one that goes out.
const CALLS: [(usize, Code); 2] =
    [(0x2A2_E99A, Code::new(5, 0x9087_7a18_1561_11bb)), (0x2A2_EBEE, Code::new(5, 0x15c7_2a6f_54b5_dd4a))];
/// The widget a reference names, or 0. The function above asks it for the same one.
const WIDGET_OF: (usize, Code) = (0x2A2_C040, Code::new(17, 0x226e_d036_3e07_1dc7));
/// The address of the animations of a widget's screen, which the function above asks for further on.
const ANIMATIONS_OF: (usize, Code) = (0x1A3_47F0, Code::new(21, 0x1f69_4e84_5af9_dff6));

/// In the object that shows pages: the last animation's number, the address of its screen's animations, and the reference to
/// the widget that is animated.
const NUMBER: usize = 0x2D8;
const ANIMATIONS: usize = 0x2E0;
const ANIMATED: usize = 0x308;

type Play = unsafe extern "system" fn(usize, usize, u32);
type Lookup = unsafe extern "system" fn(usize) -> usize;

/// Where the image is.
static BASE: AtomicUsize = AtomicUsize::new(0);
static FORGOTTEN: AtomicUsize = AtomicUsize::new(0);

/// Forgets the last animation of `shows` if it is not one of the screen its page is on. Whether it was.
///
/// # Safety
/// `shows` is the title's object that shows pages, on the thread that shows them, and the lookups are the title's.
unsafe fn forget_old(shows: usize, widget_of: Lookup, animations_of: Lookup) -> bool {
    let kept = (shows + ANIMATIONS) as *mut usize;
    // SAFETY: by the contract; the title's function reads the same fields and asks the same two questions.
    unsafe {
        if kept.read() == 0 {
            return false;
        }
        let widget = widget_of(((shows + ANIMATED) as *const usize).read());
        if widget == 0 || kept.read() == animations_of(widget) {
            return false;
        }
        ((shows + NUMBER) as *mut u32).write(u32::MAX);
        kept.write(0);
    }
    true
}

/// In place of the title's function at its two calls.
///
/// # Safety
/// Called by the title only, with what it gives its own function.
unsafe extern "system" fn play(shows: usize, started: usize, name: u32) {
    let base = BASE.load(Relaxed);
    // SAFETY: functions of the image at `base`, compared whole before this stood in for one of them.
    unsafe {
        let lookup = |at: usize| std::mem::transmute::<usize, Lookup>(base + at);
        if forget_old(shows, lookup(WIDGET_OF.0), lookup(ANIMATIONS_OF.0)) {
            let times = FORGOTTEN.fetch_add(1, Relaxed) + 1;
            if times.is_power_of_two() {
                tracing::info!(times, "old page: a page moved to another screen, its last animation is forgotten");
            }
        }
        std::mem::transmute::<usize, Play>(base + PLAY.0)(shows, started, name);
    }
}

/// # Safety
/// `base` is where the image of [`BUILD`] is mapped, and no title code runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    // SAFETY: the caller's: code of this image, only read.
    let read = |(rva, code): &(usize, Code)| {
        unsafe { code.read(base + rva) }.ok_or_else(|| format!("title+{rva:#x} is not the code this is for"))
    };
    for whole in [&PLAY, &WIDGET_OF, &ANIMATIONS_OF] {
        read(whole)?;
    }
    let mut calls = [[0; 5]; 2];
    for (call, at) in calls.iter_mut().zip(&CALLS) {
        call.copy_from_slice(&read(at)?);
    }
    BASE.store(base, Relaxed);
    for (call, (rva, _)) in calls.iter().zip(CALLS) {
        // SAFETY: a direct call of the title's function; ours takes the same and calls it. Each is good without the other.
        unsafe { leonida_loader::call_site(base + rva, call, play as *const () as usize) }
            .map_err(|e| format!("title+{rva:#x}: {e}"))?;
    }
    Ok(())
}

/// Puts this in the title of build `blake3_hex` at `base`, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_OLD_PAGE") {
        tracing::info!("old page: as the title has it (LEONIDA_OLD_PAGE)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    // SAFETY: the image is this build's (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::debug!("old page: a page that moved to another screen forgets its last animation"),
        Err(e) => tracing::warn!("old page: left as the title has it: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reference's own address is its widget here, and a screen's animations stand 0x40 into the widget.
    extern "system" fn widget(reference: usize) -> usize {
        reference
    }
    extern "system" fn animations(widget: usize) -> usize {
        widget + 0x40
    }

    #[test]
    fn only_an_animation_of_another_screen_is_forgotten() {
        let asked = |number: u32, kept: usize, animated: usize| {
            let mut shows = [0usize; ANIMATED / 8 + 1];
            (shows[NUMBER / 8], shows[ANIMATIONS / 8], shows[ANIMATED / 8]) = (number as usize, kept, animated);
            // SAFETY: an object as large as what is read, and the lookups above.
            let forgot = unsafe { forget_old(shows.as_mut_ptr() as usize, widget, animations) };
            (forgot, shows[NUMBER / 8] as u32, shows[ANIMATIONS / 8])
        };
        assert_eq!(asked(5, 0x1040, 0x2000), (true, u32::MAX, 0), "the page is on another screen");
        assert_eq!(asked(5, 0x2040, 0x2000), (false, 5, 0x2040), "the same screen");
        assert_eq!(asked(5, 0x1040, 0), (false, 5, 0x1040), "no widget: the title leaves before it asks");
        assert_eq!(asked(u32::MAX, 0, 0x2000), (false, u32::MAX, 0), "no animation yet");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_places_are_the_titles() {
        use iced_x86::{Decoder, DecoderOptions};
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for (rva, code) in [PLAY, WIDGET_OF, ANIMATIONS_OF].iter().chain(&CALLS) {
            assert!(code.is(bytes(*rva, code.length())), "title+{rva:#x}");
        }
        let decoded = |at: usize, len: usize| Decoder::with_ip(64, bytes(at, len), at as u64, DecoderOptions::NONE);
        for (rva, _) in CALLS {
            assert_eq!(decoded(rva, 5).decode().near_branch64(), PLAY.0 as u64);
        }
        // It asks the same two questions, and reads what is forgotten here.
        let all: Vec<_> = decoded(PLAY.0, PLAY.1.length()).iter().collect();
        for asked in [WIDGET_OF.0, ANIMATIONS_OF.0] {
            assert!(all.iter().any(|i| i.near_branch64() == asked as u64), "{asked:#x}");
        }
        for field in [NUMBER, ANIMATIONS, ANIMATED] {
            assert!(all.iter().any(|i| i.memory_displacement64() == field as u64), "{field:#x}");
        }
    }
}
