//! The place of a session in the game's update, where the menu's work has it already.

/// The session's turn where the menu's work failed.
///
/// # Safety
/// On the game's thread, from its deferred call.
pub(super) unsafe fn session_alone(_game: &super::Game, _update: u64) {
    leonida_native_online::step();
}
