// Portions copied from larp (https://github.com/gamingwithhomie/larp), commit 5b171e5, GPL-3.0-or-later, by its contributors; modified 2026-12-06 for Mandy.
//! The upscaler changed while the title runs (`LEONIDA_LIVE_UPSCALER=1`, off by default).
//!
//! The title makes its render-size targets and its FidelityFX upscaler's context again at its frame reset, which
//! its own settings ask for with a request byte. When the settings menu changes `LEONIDA_UPSCALE`, the change is
//! taken at such a reset: the render thread, as it begins a frame, raises the request while the value asked for is
//! not the one taken, and the reset's first callback (the one that sets the output and render size) takes it, so the
//! reset destroys the old context and makes the new one with the new choice.
//!
//! The thread matters: the render thread tests the request twice at a frame's end, before and after it lets the
//! update thread go on. A reset found at the first test runs while the update thread waits; found only at the second,
//! it runs while the update thread builds the next frame, which is then recorded with pointers the reset freed (a
//! crash). Raised on the render thread at its frame's begin, the request is there at the first test.
//!
//! Only offsets and short entry bytes of the 1.0.2.1 build are here (asset policy); each is compared before it is
//! written, and a hook that is not placed leaves the change for the next start.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// `LEONIDA_LIVE_UPSCALER=1`: the menu's upscaler is taken while running; off by default.
pub const LIVE_UPSCALER_ENV: &str = "LEONIDA_LIVE_UPSCALER";
/// The setting taken at the reset.
pub const UPSCALE_ENV: &str = "LEONIDA_UPSCALE";

/// The frame reset's callback that sets the output and render size: `push rsi; sub rsp, 210h`.
const RESET_SIZES: usize = 0x261_92A0;
const RESET_SIZES_ENTRY: [u8; 8] = [0x56, 0x48, 0x81, 0xEC, 0x10, 0x02, 0x00, 0x00];
/// The title's frame reset request, a byte its settings set to 1.
const RESET_REQUEST: usize = 0x75D_E420;
/// The render thread's post of a frame's token, at the begin of each of its frames: `sub rsp, 58h`, then a
/// RIP-relative load (its displacement at 7).
const FRAME_BEGIN: usize = 0x248_44D0;
const FRAME_BEGIN_ENTRY: [u8; 11] = [0x48, 0x83, 0xEC, 0x58, 0x48, 0x8B, 0x05, 0x2D, 0x9E, 0x86, 0x04];
const FRAME_BEGIN_RIP: [usize; 1] = [7];

static RESET_SIZES_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static FRAME_BEGIN_AS_WAS: AtomicUsize = AtomicUsize::new(0);
/// The request byte's address; 0 until the hooks are placed.
static REQUEST: AtomicUsize = AtomicUsize::new(0);
/// Both hooks placed: what is asked is taken while running.
static LIVE: AtomicBool = AtomicBool::new(false);
/// The value taken at the start or at the last reset (`None`: unset).
static TAKEN: Mutex<Option<Option<String>>> = Mutex::new(None);

/// Whether [`LIVE_UPSCALER_ENV`]'s value asks for it: set to anything but `0`.
pub fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

/// Whether the hooks are placed and a change of [`UPSCALE_ENV`] is taken while running.
pub fn live() -> bool {
    LIVE.load(Ordering::Relaxed)
}

fn asked_now() -> Option<String> {
    std::env::var(UPSCALE_ENV).ok().filter(|v| !v.is_empty())
}

fn taken_slot() -> std::sync::MutexGuard<'static, Option<Option<String>>> {
    TAKEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The upscaler the title is answered with: the value taken at the last reset while live (first asked: the start's),
/// else [`UPSCALE_ENV`] as it is.
pub fn upscale() -> Option<String> {
    if !live() {
        return asked_now();
    }
    taken_slot().get_or_insert_with(asked_now).clone()
}

/// In place of the render thread's frame begin: the request raised while the value asked for is not the one taken.
extern "system" fn frame_begins(token: u64) -> u64 {
    let request = REQUEST.load(Ordering::Relaxed);
    if request != 0 {
        let pending = taken_slot().as_ref().is_some_and(|taken| *taken != asked_now());
        if pending {
            // SAFETY: the title's request byte in its mapped image, which its own settings set to 1.
            unsafe { (request as *mut u8).write_volatile(1) };
        }
    }
    // SAFETY: the function as it was, stored before the detour was written.
    let original: extern "system" fn(u64) -> u64 =
        unsafe { std::mem::transmute(FRAME_BEGIN_AS_WAS.load(Ordering::Acquire)) };
    original(token)
}

/// In place of the reset's size callback: what is asked is taken, then the callback, and every later callback of
/// the reset (the upscaler's context among them) sees the new value.
extern "system" fn reset_sizes() {
    let asked = asked_now();
    let was = taken_slot().replace(asked.clone());
    if was.is_some_and(|was| was != asked) {
        tracing::info!(
            upscale = asked.as_deref().unwrap_or("(game)"),
            "upscaler: the menu's choice taken at the title's frame reset ({LIVE_UPSCALER_ENV})"
        );
    }
    // SAFETY: the function as it was, which takes and returns nothing.
    let original: extern "system" fn() = unsafe { std::mem::transmute(RESET_SIZES_AS_WAS.load(Ordering::Acquire)) };
    original()
}

/// Places the two hooks in the image at `base` whose original BLAKE3 is `hash`, when [`LIVE_UPSCALER_ENV`] asks;
/// whether both are placed.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked(std::env::var(LIVE_UPSCALER_ENV).ok().as_deref()) {
        return false;
    }
    // SAFETY: forwarded.
    let placed = crate::hooks::is_build_1_0_2_1(hash) && unsafe { place_hooks(base) };
    if !placed {
        // The menu reads the switch to show the upscaler as live: not placed, it is a restart again.
        // SAFETY: before the title runs; std's environment lock covers our readers.
        unsafe { std::env::remove_var(LIVE_UPSCALER_ENV) };
    }
    placed
}

/// Both hooks at `base`; whether both are placed.
///
/// # Safety
/// As [`place`], for the 1.0.2.1 image.
unsafe fn place_hooks(base: usize) -> bool {
    // SAFETY: the build's image, compared first by `detour`; no title code runs yet.
    if let Err(e) = unsafe {
        crate::detour::detour(
            base + RESET_SIZES,
            &RESET_SIZES_ENTRY,
            &[],
            reset_sizes as *const () as usize,
            &RESET_SIZES_AS_WAS,
        )
    } {
        tracing::warn!("{LIVE_UPSCALER_ENV}: hook the frame reset's size callback at title+{RESET_SIZES:#x} not placed: {e}; the upscaler changes at the next start");
        return false;
    }
    // SAFETY: as above.
    if let Err(e) = unsafe {
        crate::detour::detour(
            base + FRAME_BEGIN,
            &FRAME_BEGIN_ENTRY,
            &FRAME_BEGIN_RIP,
            frame_begins as *const () as usize,
            &FRAME_BEGIN_AS_WAS,
        )
    } {
        // The reset hook alone takes what is asked at a reset the title's own settings raise: harmless.
        tracing::warn!("{LIVE_UPSCALER_ENV}: hook the render thread's frame begin at title+{FRAME_BEGIN:#x} not placed: {e}; the upscaler changes at the next start");
        return false;
    }
    REQUEST.store(base + RESET_REQUEST, Ordering::Relaxed);
    LIVE.store(true, Ordering::Relaxed);
    tracing::debug!("upscaler: a change of {UPSCALE_ENV} is taken at the title's frame reset");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_asked() {
        assert!(!asked(None));
        assert!(!asked(Some("")));
        assert!(!asked(Some(" 0")));
        assert!(asked(Some("1")));
    }

    #[test]
    fn the_entries_are_short_and_whole() {
        assert!((5..=16).contains(&RESET_SIZES_ENTRY.len()));
        assert!((5..=16).contains(&FRAME_BEGIN_ENTRY.len()));
        assert!(FRAME_BEGIN_RIP.iter().all(|&at| at + 4 <= FRAME_BEGIN_ENTRY.len()));
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        let other = blake3::hash(b"another build");
        // SAFETY: refused by the switch or the hash before anything is read.
        assert!(!unsafe { place(0x1000, &other) });
        assert!(!live());
    }
}
