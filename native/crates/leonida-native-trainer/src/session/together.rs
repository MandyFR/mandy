//! The menu's page of a session (`together.*`): without one the menu does not show it.
use leonida_menu::model::Value;

pub(super) fn waits(_frame: u64) -> bool {
    false
}

/// # Safety
/// On the game's thread, from its deferred call.
pub(super) unsafe fn step(_game: &super::Game, _frame: u64) {}

pub(super) fn available(_id: &str) -> Option<Result<(), String>> {
    None
}

pub(super) fn value(_id: &str) -> Option<Value> {
    None
}

pub(super) fn apply(_id: &str, _value: Value) -> Option<Result<Option<String>, String>> {
    None
}
