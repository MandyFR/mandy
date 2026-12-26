//! What the game's every update brings here while its call is ours ([`crate::online::each_update`]), before the session's turn.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Whose streets these are, for how many people and cars the player wants: the engine around has the two numbers. And in a session how the pad is held,
/// which the usual engine tells it as the pad is read.
pub(crate) fn streets_are_anothers(yes: bool) {
    static TOLD: AtomicBool = AtomicBool::new(false);
    let Some(host) = crate::host() else { return };
    if TOLD.swap(yes, Relaxed) != yes {
        (host.streets_are_anothers)(yes);
    }
    if crate::online::active() {
        let (buttons, left, right) = (host.pad)();
        crate::online::pad(buttons, left, right);
    }
}
