//! What the player has besides the game's own (docs/PC_SYSTEM.md, "The player's things"): profiles, and the game
//! begun anew. The menu's rows call these; each of them comes back at once or after some reading and writing, and none asks anybody anything: what
//! could lose something says [`Done::AsksFirst`] until it is called with `sure`.
pub mod profiles;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::system;
use profiles::Profile;

/// Which profile plays.
pub(crate) const PROFILE: &str = "LEONIDA_NATIVE_PROFILE";

/// What came of a wish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Yes,
    /// Nothing has changed yet: the player has to say yes to this first.
    AsksFirst(&'static str),
}

/// The folder of the player's data that all profiles share (`settings.ini`, `crashes.log`).
static SHARED: OnceLock<PathBuf> = OnceLock::new();

/// At the start, once nobody else plays: settles who does, and says where the profile's `saves` and `storage`
/// are. `data`: the player's folder.
pub(crate) fn begins(data: &Path) -> PathBuf {
    let _ = SHARED.set(data.to_owned());
    let mut all = profiles::load(data);
    let listed = all.len();
    all.push(profiles::benchmark());
    let wanted = std::env::var(PROFILE).ok().map(|id| id.trim().to_owned()).filter(|id| !id.is_empty());
    let found = wanted.as_ref().and_then(|id| all.iter().find(|p| p.id == *id));
    if let (Some(id), None) = (&wanted, found) {
        tracing::warn!("{PROFILE}={id}: there is no such profile; the first one plays");
    }
    let plays = found.unwrap_or(&all[0]).clone();
    let own = profiles::folder(data, &plays.id);
    if listed > 1 || plays.id != profiles::MAIN {
        tracing::info!("profile {} of {} plays ({}), with its saves in {}", plays.id, listed, plays.name, own.display());
    }
    profiles::set_active(data, plays);
    own
}

// ---- Profiles ----------------------------------------------------------------------------------------------------------------------------

/// All profiles, the first one first.
pub fn all_profiles() -> Vec<Profile> {
    SHARED.get().map(|data| profiles::load(data)).unwrap_or_default()
}

/// One more, with saves of its own; `None`: there are as many as there can be. It plays once it is switched to.
pub fn add_profile() -> std::io::Result<Option<Profile>> {
    profiles::add(shared()?)
}

/// Starts the game again with this profile.
pub fn switch_profile(id: &str) -> Result<(), String> {
    if !all_profiles().iter().any(|p| p.id == id) {
        return Err(format!("there is no profile {id}"));
    }
    system::again(vec![(PROFILE, id.to_owned())], Vec::new());
    Ok(())
}

fn shared() -> std::io::Result<&'static Path> {
    SHARED.get().map(PathBuf::as_path).ok_or_else(|| std::io::Error::other("the game has not begun"))
}

// ---- The end, and anew -------------------------------------------------------------------------------------------------------------------

/// The game ends as if its window were closed: it is told, and what it handed in to be saved is on disk before it is gone. (Every setting is written
/// as it is changed.)
pub fn save_and_quit() {
    system::end("the player leaves by the menu");
}

/// The same, and it begins again with the profile that plays now.
pub fn restart() {
    system::again(Vec::new(), Vec::new());
}

/// Begins again, and looks before play whether every pipeline is there for this card and its driver; those that are not are compiled.
pub fn preload_and_restart() {
    system::again(vec![(crate::render::ANEW, "look".to_owned())], Vec::new());
}

/// Begins again without the pipelines compiled for this card, which are then all compiled anew. (The programs and lists they are made of stay.)
pub fn clear_shaders_and_restart(sure: bool) -> Done {
    if !sure {
        return Done::AsksFirst("Every shader is compiled again before the game starts. That takes many minutes.");
    }
    system::again(vec![(crate::render::ANEW, "clear".to_owned())], Vec::new());
    Done::Yes
}
