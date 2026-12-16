//! Leonida's in-game trainer menu: off until the settings' `trainer` option
//! is on (F1, `settings.ini`, the launcher; [`set_trainer`]), then F4, or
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
//! - [`input`]: keys and pad buttons to presses, and what is kept from the
//!   title while the menu is open.
//! - [`font`], `gdi`, [`paint`]: glyphs from the system's fonts and the
//!   menu painted on the CPU; the GPU side lays it over the frame at
//!   present (`leonida-gpu`, `host/trainer.rs`).
//! - [`overlay`], [`mods`]: what the Lua mods (`leonida-lua`) draw over the
//!   picture, and the "Mods" page they add to the menu.
//! - [`png`]: an encoder for the previews.
//!
//! Single player only: nothing here reaches other players or anything
//! online.

pub mod actions;
mod app;
pub mod font;
#[cfg(windows)]
pub mod gdi;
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
pub mod png;
#[cfg(windows)]
pub mod poll;
pub mod settings;
pub mod shown;
pub mod style;
pub mod tree;
mod vehicle_signs;
pub mod vehicles;
pub mod weapons;

pub use app::{
    App, Frame, VISIBLE, enabled, frame, host_pad_buttons, is_open, pad_taken, pad_toggle,
    pad_toggles, preview, scale_for, set_height, set_host_pad_buttons, set_settings_pad,
    set_trainer, start, system_fonts, withheld_key, withheld_pad,
};
pub use knobs::{DRAW, LUA_DRAW, SHOT, work};
