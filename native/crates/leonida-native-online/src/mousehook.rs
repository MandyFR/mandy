//! Whether the game shows its own menu or map: read where the usual engine reads it, for the pause does not say it in a session, whose world goes on.
use std::sync::atomic::{AtomicUsize, Ordering};

/// The game's program of the build these places are known of; 0: another.
static KNOWN: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn known(base: usize) {
    KNOWN.store(base, Ordering::Release);
}

include!(concat!(env!("OUT_DIR"), "/menus.rs"));

/// What of the game's covers its world by [`is_world_covered`], in a word for the log.
pub(crate) fn covered_by() -> Option<&'static str> {
    let base = KNOWN.load(Ordering::Acquire);
    if base == 0 {
        return None;
    }
    let flags = [(UI_FRONTEND_ACTIVE, "its start screens"), (USER_PAUSE, "a pause of the player's"), (MENU_PAUSE, "a pause of a menu's"), (SYS_PAUSE, "a pause of its own")];
    // SAFETY: as in `is_world_covered`.
    let up = flags.into_iter().find(|(at, _)| unsafe { *((base + at) as *const u8) } != 0);
    up.map(|(_, what)| what).or_else(|| is_title_menu_open().then_some("one of its menus or the map"))
}
