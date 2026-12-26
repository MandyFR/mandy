//! Whether the game shows its own menu or map: read where the usual engine reads it, for the pause does not say it in a session, whose world goes on.
use std::sync::atomic::{AtomicUsize, Ordering};

/// The game's program of the build these places are known of; 0: another.
static KNOWN: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn known(base: usize) {
    KNOWN.store(base, Ordering::Release);
}

include!(concat!(env!("OUT_DIR"), "/menus.rs"));
