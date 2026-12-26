//! What of the usual engine's F1 is read out of its source as it stands (`build.rs`): the pages and their rows, the start options with their values, the
//! controls and the two layouts of keys, and the functions that read and write `controls.ini`.
#![allow(clippy::all, dead_code, reason = "another crate's source")]
use std::collections::HashMap;

use leonida_game::settings::Target;

/// Where a start option is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Store {
    /// The menu's own file, by its key.
    Menu,
    /// `controls.ini`, by its key.
    Controls,
}

/// A start option: its values as kept, the first its default, with the name of each (or the key of its text).
pub(crate) struct Start {
    pub(crate) key: &'static str,
    pub(crate) store: Store,
    pub(crate) values: &'static [(&'static str, &'static str)],
    /// The variable of the usual engine that goes before it.
    pub(crate) first: Option<&'static str>,
}

/// A control of `controls.ini`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ControlMeta {
    pub(crate) key: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) default_text: &'static str,
}

/// The limits of some options that a variable of the usual engine lifts: here they hold.
#[derive(Clone, Copy, Default)]
pub(crate) struct Free {
    pub(crate) local: bool,
    pub(crate) gi_ultra: bool,
    pub(crate) trees: bool,
}

include!(concat!(env!("OUT_DIR"), "/usual.rs"));

/// F5 on foot, F6 the mouse, F8 a vehicle's camera: keys of this engine's input, as of the usual one's.
pub(crate) fn refused_keys(vk: u8) -> bool {
    matches!(vk, 0x74 | 0x75 | 0x77)
}
