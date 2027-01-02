//! What of the usual engine's F1 is read out of its source as it stands (`build.rs`): the pages and their rows, the start options with their values, the
//! controls and the two layouts of keys, and the functions that read and write `controls.ini`.
#![allow(clippy::all, dead_code, reason = "another crate's source")]
use std::collections::HashMap;

use leonida_core::pad::{Letters, letters_in_layout};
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
#[derive(Clone, Copy)]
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
}

include!(concat!(env!("OUT_DIR"), "/usual.rs"));

/// The start options only this engine has: rows of its `rows.rs` by their keys, with the same words. The usual engine's menu has none of them.
const NATIVE_STARTS: &[Start] = &[
    Start { key: "cores", store: Store::Menu, values: &[("free", "look.start.cores.free"), ("ccd", "look.start.cores.ccd")], first: None },
    Start { key: "fog_filter", store: Store::Menu, values: &[("0", "menu.choice.off"), ("1", "menu.choice.on")], first: None },
    Start { key: "water_filter", store: Store::Menu, values: &[("0", "menu.choice.off"), ("1", "menu.choice.on")], first: None },
    Start {
        key: "path_tracing",
        store: Store::Menu,
        values: &[("off", "menu.choice.off"), ("lite", "look.start.path_tracing.lite"), ("full", "look.start.path_tracing.full")],
        first: None,
    },
    Start {
        key: "hair",
        store: Store::Menu,
        values: &[("fine", "look.start.hair.fine"), ("softer", "look.start.hair.softer"), ("game", "look.start.hair.game")],
        first: None,
    },
    Start { key: "ds_speed_limiter", store: Store::Menu, values: &[("0", "menu.choice.off"), ("1", "menu.choice.on")], first: None },
    Start { key: "sc_haptics", store: Store::Menu, values: &[("1", "menu.choice.on"), ("0", "menu.choice.off")], first: None },
    // (Times the controller's own turning.)
    Start {
        key: "sc_gyro",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("0.5", "50 %"), ("1", "100 %"), ("1.5", "150 %"), ("2", "200 %"), ("3", "300 %")],
        first: None,
    },
];

/// Where they stand: the page, the section of it and the row, at the section's end.
pub(crate) const ADDED: &[(&str, &str, &str)] = &[
    ("look.tab.picture", "look.section.upscaler", "+hair"),
    ("look.tab.quality", "look.section.light", "+path_tracing"),
    ("look.tab.quality", "look.section.water", "+fog_filter"),
    ("look.tab.quality", "look.section.water", "+water_filter"),
    ("look.tab.controls", "look.section.ds_triggers", "+ds_speed_limiter"),
    ("look.tab.controls", "look.section.pad", "+sc_haptics"),
    ("look.tab.controls", "look.section.pad", "+sc_gyro"),
    ("look.tab.advanced", "look.section.trouble", "+cores"),
];

const fn joined<const N: usize>(first: &[Start], then: &[Start]) -> [Start; N] {
    let mut all = [first[0]; N];
    let mut i = 0;
    while i < N {
        all[i] = if i < first.len() { first[i] } else { then[i - first.len()] };
        i += 1;
    }
    all
}

/// Every start option: the usual engine's, then this one's own.
pub(crate) const STARTS: &[Start] = &joined::<{ USUAL_STARTS.len() + NATIVE_STARTS.len() }>(USUAL_STARTS, NATIVE_STARTS);

/// F5 on foot, F6 the mouse, F8 a vehicle's camera: keys of this engine's input, as of the usual one's.
pub(crate) fn refused_keys(vk: u8) -> bool {
    matches!(vk, 0x74 | 0x75 | 0x77)
}
