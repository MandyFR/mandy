//! Playing together with this engine: the usual engine's session as it is (`build.rs` takes its files from there), so that a player of one engine and a
//! player of the other are in the same game: who comes and goes, the characters and vehicles, hits, the chat, the names over the players, F1's page.
//!
//! What that source asks of the engine around it is said once, at the start ([`provide`]): where the game is, where the player's files are, and a few
//! questions ([`Host`]). **Nothing happens for a player who plays alone**: until a session is hosted or joined no thread of it runs, no socket is open and
//! the game's code is as it was ([`online`]).
//!
//! The trainer's actions are here too ([`install`]), for a session has the game do things by the same functions, in the same turn of the game's update.
//!
//! On the way none of the functions is one this engine has taken the place of (`docs/PC_SYSTEM.md`, "Playing together").
#![allow(dead_code, unused_imports, unused_variables, unexpected_cfgs, clippy::all, reason = "another program's source, some of which only that program calls")]

// (That source names the usual engine's parts by those crates' names: here they are the few below.)
extern crate self as leonida_hle;
extern crate self as leonida_gpu;

pub mod image;
mod keys;
pub mod modules;
mod mousehook;
pub mod out;
pub mod overlay;
mod population;
pub mod settings;
pub mod sprites;
mod trainer;

include!(concat!(env!("OUT_DIR"), "/modules.rs"));

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub use online::{active, connecting, step, wants_step};
pub use settings::{page, poll, typing, typing_over_game};
pub use trainer::{Section, install};

/// The build the session's addresses are for, by the hash of its program.
pub mod hooks {
    pub const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
}

/// What of the frame generation a test of the usual engine compares: read, and nothing here.
pub mod dlssfg {
    include!(concat!(env!("OUT_DIR"), "/compared.rs"));

    pub fn compare(_what: Compared) {}
}

/// The engine around the session.
pub struct Host {
    /// F1 is open.
    pub menu_open: fn() -> bool,
    /// The pad as the game has it: its buttons, and the triggers from 0 to 1.
    pub pad: fn() -> (u32, f32, f32),
    /// Copies the player's saves to a folder while none is being written, and says how many files that were.
    pub copy_saves: fn(&Path) -> std::io::Result<usize>,
    /// The streets are the host's: how many people and cars this player wants is for their own.
    pub streets_are_anothers: fn(bool),
    /// Lays what a session shows over the picture.
    pub sprites: &'static dyn sprites::Sprites,
}

static HOST: OnceLock<Host> = OnceLock::new();
static SETTINGS: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn host() -> Option<&'static Host> {
    HOST.get()
}

/// `settings.ini`, beside which `online.ini` is and the folder of what the sessions leave.
pub(crate) fn settings_file() -> &'static Path {
    SETTINGS.get().map_or(Path::new("settings.ini"), PathBuf::as_path)
}

/// A file of the player's beside `settings.ini`.
pub fn beside_settings(name: &str) -> PathBuf {
    settings_file().with_file_name(name)
}

/// Where the game is, before any of it runs: its program mapped at `base` (whose hash is `build`), of `size` bytes with these sections; the player's
/// files are in `folder`. Keeps that and does nothing else.
pub fn provide(build: &str, base: usize, size: u32, sections: &[Section], folder: &Path, host: Host) {
    if !online::enabled() {
        return;
    }
    let _ = SETTINGS.set(folder.join("settings.ini"));
    let _ = HOST.set(host);
    if build == hooks::RETAIL_BUILD {
        mousehook::known(base);
    }
    static IMAGE: OnceLock<Arc<image::LoadedImage>> = OnceLock::new();
    let image = IMAGE.get_or_init(|| Arc::new(image::LoadedImage::new(base, trainer::info(base, size, sections))));
    game_actions::online::provide(build, image);
}

/// The game ends: the others are told, where a session is on. `most` is all that waits for it.
pub fn goodbye(most: Duration) {
    online::leave_within(most);
}

/// Why no name stands over the other players now, for the log; none: they are shown, or there is nobody.
pub fn names_hidden_by() -> Option<String> {
    let view = leonida_coop::coop::hud_view()?;
    if view.players.is_empty() {
        return None;
    }
    let old = view.at.elapsed();
    if old > Duration::from_millis(300) {
        return Some(format!("the game's last update was {} ms ago", old.as_millis()));
    }
    if view.camera.is_none() {
        return Some("the game's camera is not known".into());
    }
    if view.players.iter().all(|p| p.head.is_none()) {
        return Some("nobody has said where they are".into());
    }
    mousehook::covered_by().map(|what| format!("the game shows {what}"))
}

/// See the usual engine's of that name: its renderer takes some of the game's memory away for a moment to map it anew. This one never does.
pub(crate) fn title_memory_comes_back(_at: usize, _over_before: u64, _until: std::time::Instant) -> Option<bool> {
    Some(false)
}
