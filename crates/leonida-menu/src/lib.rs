//! Leonida's in-game trainer menu: off until the settings' `trainer` option
//! is on (F1, `settings.ini`, the launcher; [`set_trainer`]), then F4 (or the
//! player's key, [`input::set_toggle_key`]), or
//! on a pad LB + RB held then Menu held ([`pad_toggle`]), opens and closes it. `LEONIDA_MENU=0` keeps it off
//! whatever the option says, `LEONIDA_MENU=1` turns it on and
//! `LEONIDA_MENU_OPEN=1` starts it open. The Lua mods run with it off too;
//! only their "Mods" page is out of reach. It stands beside the renderer's
//! own F1 settings menu and F3 numbers panel (`leonida-gpu`, `host/menu.rs`
//! and `host/panel.rs`).
//!
//! - [`model`]: pages, items, the cursor and its back stack.
//! - [`tree`]: Leonida's pages and the backend behind them.
//! - [`actions`]: the features that need the title's scripts (none can be
//!   done yet; `docs/mod-menu.md`).
//! - [`knobs`]: the run-time settings the rest of the runtime reads, those
//!   the renderer owns and lends, and what a present has to do for the menu
//!   in one atomic load.
//! - [`shelf`]: what the player keeps from one run to the next (favourites,
//!   positions); [`places`]: the places known by name.
//! - [`flight`]: which way the player asks to go, for the free flight.
//! - [`input`]: keys and pad buttons to presses, and what is kept from the
//!   title while the menu is open.
//! - [`font`], `gdi`, [`paint`]: glyphs from the system's fonts and the
//!   menu painted on the CPU; the GPU side lays it over the frame at
//!   present (`leonida-gpu`, `host/trainer.rs`).
//! - [`overlay`], [`mods`]: what the Lua mods (`leonida-lua`) draw over the
//!   picture, and the "Mods" page they add to the menu; [`vector`]: their
//!   smooth shapes.
//! - [`png`]: an encoder for the previews.
//!
//! Nothing here reaches other players or anything online but [`together`], in a session the player
//! joined.

// Built from another checkout into the same target folder, it is built again (`.cargo/config.toml`).
const _: Option<&str> = option_env!("MANDY_SOURCE_TREE");

pub mod actions;
mod app;
pub mod embedded;
pub mod font;
#[cfg(windows)]
pub mod gdi;
pub mod flight;
pub mod hud;
pub mod i18n;
mod i18n_table;
pub mod i18n_trainer;
pub mod icons;
mod mark;
pub mod input;
pub mod knobs;
pub mod model;
pub mod mods;
pub mod overlay;
pub mod paint;
pub mod peds;
pub mod places;
pub mod png;
#[cfg(windows)]
pub mod poll;
pub mod settings;
pub mod shelf;
pub mod shown;
pub mod style;
pub mod together;
pub mod tree;
mod vehicle_signs;
pub mod vector;
pub mod vehicles;
pub mod weapons;
mod woff2;

pub use app::{
    App, Frame, VISIBLE, enabled, frame, host_pad_buttons, is_open, pad_taken, pad_toggle,
    pad_toggles, preview, preview_typed, scale_for, set_height, set_host_pad_buttons, set_settings_pad, typing,
    set_trainer, start, system_fonts, withheld_key, withheld_pad,
};
pub use knobs::{DRAW, LUA_DRAW, SHOT, work};
