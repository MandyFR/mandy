//! The Mods page: third-party mods from the launcher's own catalogue (`catalogue/mods.json`, compiled in), installed
//! into the mods folder leonida.exe loads its native mods from (`apps/leonida/src/mods.rs`: every `.dll` / `.asi` of
//! `<exe-dir>\mods` and of the folder above's `mods`, the `.asi` files beside `ViceHook.dll` left to ViceHook).
//!
//! - Each mod is one or more release files of its official repository, pinned by size and SHA-256. A file whose hash
//!   the catalogue does not have yet ("pending") is never downloaded: the page says why the mod cannot be installed yet.
//! - A download goes to a temporary file outside the mods folder and is checked (size, then SHA-256) before anything is
//!   written there. Only then are the mod's files staged beside their place and moved in, all paths checked to stay
//!   inside the mods folder (no `..`, no absolute path, no link leading out).
//! - A file already in the mods folder that the launcher did not write for this mod is never replaced: the install
//!   stops before writing anything.
//! - What the launcher wrote is listed, with each file's SHA-256 and the folders it made, in the manifest
//!   ([`MANIFEST`]) in the mods folder. Remove deletes only those files, and only while they still have the bytes the
//!   launcher wrote (a file the player or the mod changed stays), then the folders it made once they are empty.
//! - A mod can come with settings the launcher writes beside it ([`Setting`]), such as the line that turns a mod's own
//!   updater off: a mod that replaced its file by itself would no longer be the file checked here. They are written only
//!   where there is none yet, and are the player's to change afterwards.
//! - A mod the player brings from elsewhere goes in the same record (`mods/import.rs`): it is turned off, kept in the
//!   profiles and removed like the others.
//! - A mod's own settings are changed from the page (`mods/options.rs`); an update leaves those the player changed.
//! - The last changes can be taken back, and a mod's version before its update comes back (`mods/history.rs`).

pub mod history;
pub mod import;
mod ini;
pub mod options;
mod pe;
pub mod order;
pub mod profiles;
pub mod recovery;
pub mod releases;
pub mod sources;
pub mod switch;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::runtimes::{hash, verify};

/// The catalogue, as shipped with the launcher.
const CATALOGUE: &str = include_str!("../catalogue/mods.json");
/// The launcher's record of what it wrote, in the mods folder.
pub const MANIFEST: &str = "launcher-mods.json";
/// The largest file the launcher writes from a mod's archive.
const MAX_MEMBER: u64 = 192 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Menu,
    Camera,
    Driving,
    Picture,
    Sound,
    World,
    Comfort,
    Multiplayer,
}

/// Why a mod is not offered for download yet: the page says it in the player's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Waits {
    /// Its file is built in public from its code: the maintainers still have to read it through and try it in the game.
    Trial,
    /// Its author builds the file on their own PC: nothing shows yet that it is made of the public code.
    Source,
}

/// What a key of Mandy's own does while the game is played: the page says it on the card of a mod that reads the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Use {
    /// The F1 menu.
    Menu,
    /// The performance panel.
    Panel,
    /// The trainer menu, when it is on.
    Trainer,
    /// Walking or driving keys, by hand.
    OnFoot,
    /// The mouse held by the game or let go, and how fast it turns.
    Mouse,
    FirstPerson,
    /// The camera that turns back behind the car.
    VehicleCamera,
    /// Writing to the others, and taking what one holds out: in an online session only.
    Online,
    /// A control of the game.
    Game,
}

/// The keys Mandy reads while the game is played, as it comes (F1 changes most of them): the F keys, then the default
/// layout of `docs/controls.example.ini`. The pilot's keys are left out: they are read in the pilot's seat only.
const OURS: [(&str, Use); 45] = [
    ("F1", Use::Menu),
    ("F3", Use::Panel),
    ("F4", Use::Trainer),
    ("F5", Use::OnFoot),
    ("F6", Use::Mouse),
    ("F7", Use::FirstPerson),
    ("F8", Use::VehicleCamera),
    ("[", Use::Mouse),
    ("]", Use::Mouse),
    ("Y", Use::Online),
    ("U", Use::Online),
    ("W", Use::Game),
    ("A", Use::Game),
    ("S", Use::Game),
    ("D", Use::Game),
    ("B", Use::Game),
    ("C", Use::Game),
    ("E", Use::Game),
    ("F", Use::Game),
    ("G", Use::Game),
    ("H", Use::Game),
    ("M", Use::Game),
    ("P", Use::Game),
    ("Q", Use::Game),
    ("R", Use::Game),
    ("T", Use::Game),
    ("V", Use::Game),
    ("X", Use::Game),
    ("Z", Use::Game),
    ("Tab", Use::Game),
    ("Space", Use::Game),
    ("Shift", Use::Game),
    ("Ctrl", Use::Game),
    ("Alt", Use::Game),
    ("CapsLock", Use::Game),
    ("Enter", Use::Game),
    ("Backspace", Use::Game),
    ("Esc", Use::Game),
    ("Up", Use::Game),
    ("Down", Use::Game),
    ("Left", Use::Game),
    ("Right", Use::Game),
    ("Mouse3", Use::Game),
    ("Mouse4", Use::Game),
    ("Mouse5", Use::Game),
];

/// A key of a mod that something else reads too.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clash {
    pub key: String,
    /// What it does in Mandy; none when it is another mod's.
    pub ours: Option<Use>,
    /// The mod of the folder that reads it too (its id).
    pub with: Option<String>,
}

/// A text in the launcher's six languages.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Texts {
    pub en: String,
    pub fr: String,
    pub de: String,
    pub es: String,
    pub pt: String,
    pub ru: String,
}

/// Where a part of an archive goes: `from` names a file (its path in the archive, or the end of that path after
/// leading folders) or, ending with `/`, a folder whose content is taken; `to` is its place in the mods folder (a
/// folder when it ends with `/` or is empty).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub from: String,
    pub to: String,
}

/// One release file of a mod.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// 64 hex digits, or "pending" while the file has not been checked by the maintainers.
    pub sha256: String,
    /// A plain file: its place in the mods folder.
    #[serde(default)]
    pub to: Option<String>,
    /// A `.zip`: what is taken from it and where it goes (empty: the whole archive as it is).
    #[serde(default)]
    pub files: Vec<Rule>,
}

impl Asset {
    pub fn pending(&self) -> bool {
        !is_sha256(&self.sha256)
    }

    fn is_archive(&self) -> bool {
        self.name.to_ascii_lowercase().ends_with(".zip")
    }
}

/// A small settings file the launcher writes with a mod, where there is none yet.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// Its place in the mods folder.
    pub to: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mod {
    pub id: String,
    pub name: String,
    pub author: String,
    pub kind: Kind,
    /// The release tag.
    pub version: String,
    /// The mod's official repository.
    pub repo: String,
    /// The licence its repository gives (an SPDX name such as `MIT`); empty when it gives none.
    pub licence: String,
    /// What it brings, in a few words: all its row says.
    pub pitch: Texts,
    pub description: Texts,
    /// The key it opens or works with, as the launcher installs it, written as on the keyboard; none for a mod without
    /// one.
    #[serde(default)]
    pub key: Option<String>,
    /// Every key it reads by itself while the game is played, as the launcher installs it: what [`OURS`] is compared with.
    #[serde(default)]
    pub keys: Vec<String>,
    /// The release its author has out, when it is newer than the one checked here.
    #[serde(default)]
    pub latest: Option<String>,
    /// The version of Mandy the maintainers used this very release of the mod in; none while they did not.
    #[serde(default)]
    pub tried: Option<String>,
    /// Why its files are still pending; none for a mod that can be installed.
    #[serde(default)]
    pub waits: Option<Waits>,
    /// No longer offered: shown only where its files are in the mods folder, to be removed, and never installed.
    #[serde(default)]
    pub withdrawn: bool,
    /// What players met with this version, said on its card.
    #[serde(default)]
    pub caution: Option<Texts>,
    /// Files the mod needs in the mods folder that another mod brings (ViceHook.dll).
    #[serde(default)]
    pub needs: Vec<String>,
    /// Settings files written with the mod.
    #[serde(default)]
    pub settings: Vec<Setting>,
    pub assets: Vec<Asset>,
}

impl Mod {
    /// A file of the mod has no checked SHA-256 yet: it is not installed.
    pub fn pending(&self) -> bool {
        self.assets.iter().any(Asset::pending)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalogue {
    schema: u32,
    mods: Vec<Mod>,
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_catalogue(text: &str) -> Result<Vec<Mod>> {
    let catalogue: Catalogue = serde_json::from_str(text).context("Reading the mods catalogue")?;
    ensure!(catalogue.schema == 1, "The mods catalogue has an unknown schema {}", catalogue.schema);
    Ok(catalogue.mods)
}

/// The catalogue the launcher ships.
pub fn catalogue() -> Result<&'static [Mod]> {
    static PARSED: OnceLock<std::result::Result<Vec<Mod>, String>> = OnceLock::new();
    PARSED
        .get_or_init(|| parse_catalogue(CATALOGUE).map_err(|error| format!("{error:#}")))
        .as_deref()
        .map_err(|error| anyhow!("{error}"))
}

pub fn find(id: &str) -> Result<&'static Mod> {
    catalogue()?
        .iter()
        .find(|entry| entry.id == id)
        .with_context(|| format!("{id} is not in the mods catalogue"))
}

/// The name of the catalogue's mod `id`, or else the id.
fn name_of(id: &str) -> String {
    find(id).map_or_else(|_| id.to_owned(), |entry| entry.name.clone())
}

/// The name the page gives the mod that the game loads by `file`; the file's own for one the launcher does not know.
pub fn title_of(dir: &Path, file: &str) -> String {
    let manifest = load_manifest(dir).unwrap_or_default();
    let is_it = |path: &str| path.eq_ignore_ascii_case(file);
    if let Some((id, installed)) = manifest.mods.iter().find(|(_, installed)| installed.files.iter().any(|one| is_it(&one.path))) {
        return installed.imported.as_ref().map_or_else(|| name_of(id), |origin| origin.name.clone());
    }
    let listed = catalogue().unwrap_or_default().iter().find(|entry| known_targets(entry).iter().any(|rel| is_it(&slashed(rel))));
    listed.map_or_else(|| file.to_owned(), |entry| entry.name.clone())
}

/// The name of the mod `id` of the launcher's record.
pub fn title_of_id(dir: &Path, id: &str) -> String {
    let imported = load_manifest(dir).ok().and_then(|manifest| manifest.mods.get(id)?.imported.as_ref().map(|origin| origin.name.clone()));
    imported.unwrap_or_else(|| name_of(id))
}

/// The mods folder for a leonida.exe in `exe_dir`: `<exe-dir>\mods` when it is there, else the `mods` of the folder
/// above when that one is (both are loaded; the Lua mods use the first found from the exe up), else `<exe-dir>\mods`
/// (made at the first install).
pub fn mods_dir(exe_dir: &Path) -> PathBuf {
    let beside = exe_dir.join("mods");
    if beside.is_dir() {
        return beside;
    }
    if let Some(above) = exe_dir.parent().map(|dir| dir.join("mods"))
        && above.is_dir()
    {
        return above;
    }
    beside
}

// ------------------------------------------------------------------------------------------------- the manifest

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema: u32,
    mods: BTreeMap<String, Installed>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Installed {
    version: String,
    files: Vec<Written>,
    /// The folders the launcher made for the mod (relative, `/`), removed once empty.
    #[serde(default)]
    dirs: Vec<String>,
    /// When it came in, or was updated, in seconds since 1970; 0 where an earlier launcher did not say.
    #[serde(default, skip_serializing_if = "is_zero")]
    at: u64,
    /// Where it comes from, for a mod that is not the catalogue's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    imported: Option<import::Origin>,
}

fn is_zero(number: &u64) -> bool {
    *number == 0
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Written {
    path: String,
    sha256: String,
    /// A settings file ([`Setting`]): one that is missing or was changed is not a broken install.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    setting: bool,
}

fn load_manifest(dir: &Path) -> Result<Manifest> {
    let path = dir.join(MANIFEST);
    match fs::read_to_string(&path) {
        Ok(text) => {
            let manifest: Manifest = serde_json::from_str(&text)
                .with_context(|| format!("Reading {}: the launcher does not change the mods folder", path.display()))?;
            for installed in manifest.mods.values() {
                for file in &installed.files {
                    safe_relative(&file.path)?;
                }
                for folder in &installed.dirs {
                    safe_relative(folder)?;
                }
            }
            Ok(manifest)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Manifest { schema: 1, ..Manifest::default() }),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

fn save_manifest(dir: &Path, manifest: &Manifest) -> Result<()> {
    let path = dir.join(MANIFEST);
    if manifest.mods.is_empty() {
        return match fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).with_context(|| format!("Deleting {}", path.display()))
            }
            _ => Ok(()),
        };
    }
    let mut text = serde_json::to_string_pretty(manifest)?;
    text.push('\n');
    let mut file = NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(&path).with_context(|| format!("Writing {}", path.display()))?;
    Ok(())
}

// ------------------------------------------------------------------------------------------------------- paths

/// A path inside the mods folder, as the catalogue, an archive or the manifest gives it (`/` or `\`): plain names
/// only, no `..`, no root, no drive, no stream (`:`), no name Windows refuses.
fn safe_relative(text: &str) -> Result<PathBuf> {
    let parts: Vec<&str> = text.split(['/', '\\']).filter(|part| !part.is_empty()).collect();
    ensure!(!parts.is_empty(), "`{text}` is not a path inside the mods folder");
    ensure!(!text.starts_with(['/', '\\']), "`{text}` is not a path inside the mods folder");
    let mut out = PathBuf::new();
    for part in parts {
        ensure!(
            part != "."
                && part != ".."
                && !part.ends_with(['.', ' '])
                && !part.chars().any(|c| matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') || c.is_control()),
            "`{text}` is not a path inside the mods folder"
        );
        out.push(part);
    }
    ensure!(
        out.components().all(|part| matches!(part, Component::Normal(_))),
        "`{text}` is not a path inside the mods folder"
    );
    Ok(out)
}

/// `rel` written with `/`, the manifest's form.
fn slashed(rel: &Path) -> String {
    rel.components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether `inner` is `outer` or inside it (both resolved), without letter case as Windows compares.
fn within(inner: &Path, outer: &Path) -> bool {
    let parts = |path: &Path| -> Vec<String> {
        path.components().map(|part| part.as_os_str().to_string_lossy().to_lowercase()).collect()
    };
    let (inner, outer) = (parts(inner), parts(outer));
    inner.len() >= outer.len() && inner[..outer.len()] == outer[..]
}

/// The folders of `rel`'s parent that do not exist yet in `root`, outermost first.
fn missing_dirs(root: &Path, rel: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut at = PathBuf::new();
    if let Some(parent) = rel.parent() {
        for part in parent.components() {
            at.push(part);
            if !root.join(&at).exists() {
                out.push(at.clone());
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------------ status

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    /// Not in the mods folder.
    NotInstalled,
    /// Installed by the launcher, this catalogue's version, every file as written.
    Installed,
    /// Installed by the launcher, another version than the catalogue's.
    Update,
    /// Installed by the launcher, but a file it wrote is missing or was changed.
    Changed,
    /// Its files are in the mods folder, put there by hand (the launcher has no record of them).
    ByHand,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub id: String,
    pub name: String,
    pub author: String,
    pub kind: Kind,
    pub version: String,
    pub repo: String,
    pub licence: String,
    pub pitch: Texts,
    pub description: Texts,
    pub key: Option<String>,
    /// Its keys that Mandy, or another mod of the folder, reads too.
    pub clashes: Vec<Clash>,
    pub latest: Option<String>,
    pub tried: Option<String>,
    pub waits: Option<Waits>,
    pub needs: Vec<String>,
    /// The catalogue's mods that bring what `needs` names (ids).
    pub needs_mods: Vec<String>,
    /// What `needs` names that is not in the mods folder, or is off.
    pub missing_needs: Vec<String>,
    /// The catalogue's mods that bring what is missing (ids).
    pub missing_mods: Vec<String>,
    /// The download, in bytes.
    pub size: u64,
    /// No checked SHA-256 yet: nothing is downloaded.
    pub pending: bool,
    /// No longer offered (`Mod::withdrawn`): it can only be removed.
    pub withdrawn: bool,
    /// What players met with this version (`Mod::caution`).
    pub caution: Option<Texts>,
    pub state: State,
    pub installed_version: Option<String>,
    /// The files of a `Changed` install that are missing or no longer as written.
    pub changed: Vec<String>,
    /// Its files the game loads by itself: they can be turned off (`mods/switch.rs`).
    pub files: Vec<String>,
    /// They are off.
    pub off: bool,
    /// All its files in the mods folder, or those the catalogue names: the page's search looks in them.
    pub parts: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub folder: PathBuf,
    pub mods: Vec<Status>,
    /// The mods the player brought from elsewhere (`mods/import.rs`).
    pub imported: Vec<import::Status>,
    /// The other mods of the folder: neither the catalogue's nor imported.
    pub others: Vec<switch::Item>,
    /// `None` when their file cannot be read: it is left as it is.
    pub profiles: Option<profiles::Summary>,
    /// The mods with settings of their own (`mods/options.rs`): the first file the game loads each by.
    pub settings: Vec<String>,
    /// The order the game loads the files in.
    pub order: order::Order,
    /// What to try when a mod spoils the game.
    pub recovery: recovery::Summary,
    /// The change that can be taken back, and the versions from before the updates.
    pub history: history::Summary,
}

/// What an install or a removal did besides: the files of the launcher it left because they were changed since.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub report: Report,
    pub kept: Vec<String>,
}

fn file_hash(path: &Path) -> Option<String> {
    File::open(path).ok().and_then(|file| hash(file).ok())
}

/// Where file `rel` of a mod is in `dir`: at its place, or beside it when the mod is off.
fn place(dir: &Path, rel: &Path) -> PathBuf {
    let own = dir.join(rel);
    if own.exists() { own } else { switch::parked(dir, &slashed(rel)).unwrap_or(own) }
}

/// The places in the mods folder the catalogue names for a mod's files (plain files and archive files; not folders).
fn known_targets(entry: &Mod) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for asset in &entry.assets {
        if asset.is_archive() {
            for rule in asset.files.iter().filter(|rule| !rule.from.ends_with('/') && !rule.from.is_empty()) {
                if let Ok(rel) = safe_relative(&file_target(rule)) {
                    out.push(rel);
                }
            }
        } else if let Ok(rel) = safe_relative(asset.to.as_deref().unwrap_or(&asset.name)) {
            out.push(rel);
        }
    }
    out
}

fn status_of(entry: &Mod, dir: &Path, manifest: &Manifest) -> Status {
    // A file of it that was imported is that mod's: this one is not there.
    let imported = import::owned(manifest);
    let targets: Vec<PathBuf> =
        known_targets(entry).into_iter().filter(|rel| !imported.contains(&slashed(rel).to_lowercase())).collect();
    let (state, installed_version, changed) = match manifest.mods.get(&entry.id) {
        Some(installed) => {
            let changed: Vec<String> = installed
                .files
                .iter()
                .filter(|file| !file.setting)
                .filter(|file| {
                    safe_relative(&file.path)
                        .ok()
                        .and_then(|rel| file_hash(&place(dir, &rel)))
                        .is_none_or(|actual| !actual.eq_ignore_ascii_case(&file.sha256))
                })
                .map(|file| file.path.clone())
                .collect();
            let state = if !changed.is_empty() {
                State::Changed
            } else if installed.version != entry.version {
                State::Update
            } else {
                State::Installed
            };
            (state, Some(installed.version.clone()), changed)
        }
        None if targets.iter().any(|rel| place(dir, rel).exists()) => (State::ByHand, None, Vec::new()),
        None => (State::NotInstalled, None, Vec::new()),
    };
    let named: Vec<String> = match manifest.mods.get(&entry.id) {
        Some(installed) => installed.files.iter().map(|file| file.path.clone()).collect(),
        None => targets.iter().map(|rel| slashed(rel)).collect(),
    };
    let parts = named.clone();
    let files: Vec<String> =
        named.into_iter().filter(|name| (switch::native(name) || switch::of_vise(name)) && place(dir, Path::new(name)).is_file()).collect();
    Status {
        id: entry.id.clone(),
        name: entry.name.clone(),
        author: entry.author.clone(),
        kind: entry.kind,
        version: entry.version.clone(),
        repo: entry.repo.clone(),
        licence: entry.licence.clone(),
        pitch: entry.pitch.clone(),
        description: entry.description.clone(),
        key: entry.key.clone(),
        clashes: Vec::new(),
        latest: entry.latest.clone(),
        tried: entry.tried.clone(),
        waits: entry.waits,
        needs: entry.needs.clone(),
        needs_mods: Vec::new(),
        missing_needs: entry
            .needs
            .iter()
            .filter(|need| safe_relative(need).map_or(true, |rel| !is_there(dir, &rel)))
            .cloned()
            .collect(),
        missing_mods: Vec::new(),
        size: entry.assets.iter().map(|asset| asset.size).sum(),
        pending: entry.pending(),
        withdrawn: entry.withdrawn,
        caution: entry.caution.clone(),
        state,
        installed_version,
        changed,
        off: files.iter().any(|name| !dir.join(name).exists()),
        files,
        parts,
    }
}

/// Whether the game finds the file `rel` of the mods folder: under Wine as under Windows, whatever its capitals.
fn is_there(dir: &Path, rel: &Path) -> bool {
    if dir.join(rel).is_file() || cfg!(windows) {
        return dir.join(rel).is_file();
    }
    let found = rel.components().try_fold(dir.to_owned(), |at, part| {
        fs::read_dir(at).ok()?.flatten().find(|entry| entry.file_name().eq_ignore_ascii_case(part)).map(|entry| entry.path())
    });
    found.is_some_and(|file| file.is_file())
}

/// The offered mods of `entries` that bring the files `needs` names, each once.
fn bringers(entries: &[Mod], needs: &[String]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| !entry.withdrawn)
        .filter(|entry| {
            let brought: Vec<String> = known_targets(entry).iter().map(|rel| slashed(rel)).collect();
            needs.iter().any(|need| brought.iter().any(|file| file.eq_ignore_ascii_case(need)))
        })
        .map(|entry| entry.id.clone())
        .collect()
}

/// The keys of `entry` that Mandy reads too, then those that a mod of `there` reads too.
fn clashes_of(entry: &Mod, there: &[&Mod]) -> Vec<Clash> {
    let ours = entry.keys.iter().filter_map(|key| {
        let (_, does) = OURS.iter().find(|(own, _)| own.eq_ignore_ascii_case(key))?;
        Some(Clash { key: key.clone(), ours: Some(*does), with: None })
    });
    let theirs = there.iter().filter(|other| other.id != entry.id).flat_map(|other| {
        let shared = entry.keys.iter().filter(|key| other.keys.iter().any(|own| own.eq_ignore_ascii_case(key)));
        shared.map(|key| Clash { key: key.clone(), ours: None, with: Some(other.id.clone()) })
    });
    ours.chain(theirs).collect()
}

fn report_for(entries: &[Mod], dir: &Path) -> Result<Report> {
    let manifest = load_manifest(dir)?;
    let mut mods: Vec<Status> = entries
        .iter()
        .map(|entry| status_of(entry, dir, &manifest))
        .filter(|status| !status.withdrawn || status.state != State::NotInstalled)
        .collect();
    let there: Vec<&Mod> = entries
        .iter()
        .filter(|entry| mods.iter().any(|status| status.id == entry.id && status.state != State::NotInstalled && !status.off))
        .collect();
    for status in &mut mods {
        status.needs_mods = bringers(entries, &status.needs);
        status.missing_mods = bringers(entries, &status.missing_needs);
        if let Some(entry) = entries.iter().find(|entry| entry.id == status.id) {
            status.clashes = clashes_of(entry, &there);
        }
    }
    // A folder whose mods cannot be switched (a linked one) still has its catalogue.
    let mut others = switch::scan(dir).unwrap_or_default();
    let imported = import::statuses(dir, &manifest);
    let known = mods.iter().flat_map(|status| &status.files).chain(imported.iter().flat_map(|status| &status.files));
    let listed: BTreeSet<String> = known.map(|name| name.to_lowercase()).collect();
    others.retain(|item| !listed.contains(&item.name.to_lowercase()));
    let loaded = mods.iter().map(|status| status.files.clone()).chain(imported.iter().map(|status| status.files.clone()));
    let loaded = loaded.chain(others.iter().map(|item| vec![item.name.clone()]));
    let settings = loaded.filter(|files| options::has(dir, files)).filter_map(|files| files.into_iter().next()).collect();
    Ok(Report { folder: dir.to_owned(), mods, imported, others, settings, order: order::summary(dir)?, profiles: None, recovery: recovery::Summary::default(), history: history::Summary::default() })
}

/// The catalogue's mods and their state in `dir` (a withdrawn one only where its files are there), the other ones
/// there, and the profiles kept in `base`.
pub fn report(base: &Path, dir: &Path) -> Result<Report> {
    Ok(Report {
        profiles: profiles::summary(base).ok(),
        recovery: recovery::summary(base, dir),
        history: history::summary(base, dir),
        ..report_for(catalogue()?, dir)?
    })
}

// ------------------------------------------------------------------------------------------------------ install

/// Where a file rule's file goes: `to`, or `to` + the file's name when `to` is a folder.
fn file_target(rule: &Rule) -> String {
    if rule.to.is_empty() || rule.to.ends_with(['/', '\\']) {
        let name = rule.from.rsplit(['/', '\\']).next().unwrap_or(&rule.from);
        format!("{}{name}", rule.to)
    } else {
        rule.to.clone()
    }
}

/// Where what is written comes from: a part of a verified download, or the catalogue itself.
enum Source {
    /// The whole downloaded file (asset index).
    Whole(usize),
    /// A member of the downloaded archive (asset index, member index).
    Member(usize, usize),
    /// A settings file of the catalogue (its index).
    Setting(usize),
}

/// The archive's files, by index, as plain relative paths written with `/`; an archive with a member whose name would
/// lead out of the folder it is unpacked in is refused whole.
fn archive_files(archive: &mut ZipArchive<File>) -> Result<Vec<(usize, String)>> {
    let mut out = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_owned();
        let rel = entry
            .enclosed_name()
            .and_then(|path| safe_relative(&path.to_string_lossy()).ok())
            .with_context(|| format!("The archive holds `{name}`, a path that leads out of its folder: nothing was written"))?;
        out.push((index, slashed(&rel)));
    }
    Ok(out)
}

/// Where the content of folder rule `from` starts in `path`: the length of the prefix up to the end of `from`, found
/// at the path's start or after a leading folder (letter case ignored).
fn folder_prefix(path: &str, from: &str) -> Option<usize> {
    let (path_l, from_l) = (path.to_lowercase(), from.to_lowercase());
    if path_l.starts_with(&from_l) {
        return Some(from_l.len());
    }
    path_l.find(&format!("/{from_l}")).map(|at| at + 1 + from_l.len())
}

/// The archive's files mapped by `rules` to their place in the mods folder. Every rule must find its file (one file
/// only) or folder (under one place only), else nothing is installed.
fn map_archive(files: &[(usize, String)], rules: &[Rule], name: &str) -> Result<Vec<(usize, String)>> {
    if rules.is_empty() {
        return Ok(files.to_vec());
    }
    let mut out = Vec::new();
    for rule in rules {
        let from = rule.from.replace('\\', "/");
        if from.is_empty() || from.ends_with('/') {
            let mut prefixes = BTreeSet::new();
            let mut found = Vec::new();
            for (index, path) in files {
                let start = if from.is_empty() { Some(0) } else { folder_prefix(path, &from) };
                if let Some(start) = start {
                    prefixes.insert(path[..start].to_lowercase());
                    found.push((*index, format!("{}{}", rule.to.replace('\\', "/"), &path[start..])));
                }
            }
            ensure!(!found.is_empty(), "{name} has no folder `{from}`: nothing was written");
            ensure!(prefixes.len() == 1, "{name} has more than one folder `{from}`: nothing was written");
            out.extend(found);
        } else {
            let from_l = from.to_lowercase();
            let found: Vec<_> = files
                .iter()
                .filter(|(_, path)| {
                    let path = path.to_lowercase();
                    path == from_l || path.ends_with(&format!("/{from_l}"))
                })
                .collect();
            ensure!(!found.is_empty(), "{name} has no file `{from}`: nothing was written");
            ensure!(found.len() == 1, "{name} has more than one file `{from}`: nothing was written");
            out.push((found[0].0, file_target(rule)));
        }
    }
    Ok(out)
}

/// A downloaded release file, checked.
struct Verified {
    file: File,
    archive: Option<ZipArchive<File>>,
}

fn check_download(asset: &Asset, mut file: File) -> Result<Verified> {
    let size = file.metadata()?.len();
    ensure!(
        size == asset.size,
        "{} is {size} bytes, the catalogue says {}: nothing was written",
        asset.name,
        asset.size
    );
    file.seek(SeekFrom::Start(0))?;
    verify(&hash(&mut file)?, &asset.sha256, &asset.name).context("Nothing was written")?;
    file.seek(SeekFrom::Start(0))?;
    let archive = if asset.is_archive() {
        Some(ZipArchive::new(file.try_clone()?).with_context(|| format!("Opening {}", asset.name))?)
    } else {
        None
    };
    Ok(Verified { file, archive })
}

/// Writes one planned file beside its place (not yet in it) and gives its SHA-256.
fn stage(source: impl Read, parent: &Path, rel: &str) -> Result<(NamedTempFile, String)> {
    let mut output = NamedTempFile::new_in(parent)?;
    let bytes = std::io::copy(&mut source.take(MAX_MEMBER + 1), &mut output)?;
    ensure!(bytes <= MAX_MEMBER, "{rel} exceeds the file size limit");
    output.seek(SeekFrom::Start(0))?;
    let sha = hash(&mut output)?;
    output.as_file().sync_all()?;
    Ok((output, sha))
}

/// Where the files of a mod go.
struct Layout {
    files: Vec<(Source, PathBuf)>,
    /// What the record says of the settings that are there and stay.
    settings_kept: Vec<Written>,
}

/// Lays the checked `downloads` of `entry` out in `dir`: refused where a file is in the way that the launcher did not write for this mod (`previous`).
/// `off`: the mod is turned off, its files beside their places.
fn lay_out(entry: &Mod, dir: &Path, manifest: &Manifest, downloads: &mut [Verified], off: bool) -> Result<Layout> {
    let previous = manifest.mods.get(&entry.id);
    let mut plan: Vec<(Source, String)> = Vec::new();
    for (at, (asset, download)) in entry.assets.iter().zip(downloads.iter_mut()).enumerate() {
        match &mut download.archive {
            Some(archive) => {
                let files = archive_files(archive)?;
                for (index, to) in map_archive(&files, &asset.files, &asset.name)? {
                    plan.push((Source::Member(at, index), to));
                }
            }
            None => plan.push((Source::Whole(at), asset.to.clone().unwrap_or_else(|| asset.name.clone()))),
        }
    }
    // A settings file that is there already is the player's: it stays as it is, and stays in the record if it was in it.
    let mut settings_kept = Vec::new();
    for (index, setting) in entry.settings.iter().enumerate() {
        let rel = safe_relative(&setting.to)?;
        if fs::symlink_metadata(dir.join(&rel)).is_ok() {
            let path = slashed(&rel);
            let known = previous.iter().flat_map(|installed| &installed.files).find(|file| file.path == path);
            settings_kept.extend(known.cloned());
        } else {
            plan.push((Source::Setting(index), setting.to.clone()));
        }
    }
    let mut seen = BTreeSet::new();
    let mut planned = Vec::new();
    for (source, to) in plan {
        let rel = safe_relative(&to)?;
        let key = slashed(&rel).to_lowercase();
        ensure!(key != MANIFEST && key != order::FILE, "{} would replace a file of the launcher's: nothing was written", entry.name);
        ensure!(seen.insert(key), "{} puts two files at {to}: nothing was written", entry.name);
        planned.push((source, rel));
    }

    // Nothing the launcher did not write for this mod is replaced.
    let own: BTreeSet<String> = previous
        .iter()
        .flat_map(|installed| installed.files.iter().map(|file| file.path.to_lowercase()))
        .collect();
    let others: BTreeSet<String> = manifest
        .mods
        .iter()
        .filter(|(id, _)| **id != entry.id)
        .flat_map(|(_, installed)| installed.files.iter().map(|file| file.path.to_lowercase()))
        .collect();
    // Settings the player changed are theirs, whoever brought the file: they stay.
    planned.retain(|(_, rel)| {
        let (name, target) = (slashed(rel), dir.join(rel));
        let known = previous.iter().flat_map(|installed| &installed.files).find(|file| file.path.eq_ignore_ascii_case(&name));
        let Some(file) = known.filter(|file| options::stays(&name) && target.is_file() && !import::is_as_written(&target, file)) else {
            return true;
        };
        settings_kept.push(Written { setting: true, ..file.clone() });
        false
    });
    for (_, rel) in &planned {
        let key = slashed(rel).to_lowercase();
        ensure!(
            !others.contains(&key),
            "[other-mod] {} is another mod's file: nothing was written. Remove that mod first.",
            slashed(rel)
        );
        let target = place(dir, rel);
        if fs::symlink_metadata(&target).is_ok() {
            ensure!(
                own.contains(&key) && target.is_file() && (off || target == dir.join(rel)),
                "{} is already in the mods folder and the launcher did not put it there for {}: nothing was written",
                slashed(rel),
                entry.name
            );
        }
    }
    Ok(Layout { files: planned, settings_kept })
}

/// What installing a mod does to the files of the mods folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    pub added: Vec<String>,
    pub replaced: Vec<String>,
    /// The player changed them, or may have: they stay.
    pub kept: Vec<String>,
    /// The new version no longer has them.
    pub removed: Vec<String>,
    /// Names all of it, with the version: what is installed after the player said yes is this and nothing else.
    pub digest: String,
}

/// What [`install`] would do with these downloads, which are checked first. Nothing is written.
pub fn changes(entry: &Mod, dir: &Path, fetch: &mut dyn FnMut(&Asset) -> Result<File>) -> Result<Changes> {
    let manifest = load_manifest(dir)?;
    let off = status_of(entry, dir, &manifest).off;
    let mut downloads = Vec::new();
    for asset in &entry.assets {
        downloads.push(check_download(asset, fetch(asset)?)?);
    }
    let layout = lay_out(entry, dir, &manifest, &mut downloads, off)?;
    let mut changes = Changes { kept: layout.settings_kept.into_iter().map(|file| file.path).collect(), ..Changes::default() };
    for (_, rel) in &layout.files {
        let list = if fs::symlink_metadata(place(dir, rel)).is_ok() { &mut changes.replaced } else { &mut changes.added };
        list.push(slashed(rel));
    }
    let stays: BTreeSet<String> = changes.added.iter().chain(&changes.replaced).chain(&changes.kept).map(|path| path.to_lowercase()).collect();
    for file in manifest.mods.get(&entry.id).iter().flat_map(|installed| &installed.files) {
        let path = place(dir, &safe_relative(&file.path)?);
        if stays.contains(&file.path.to_lowercase()) || fs::symlink_metadata(&path).is_err() {
            continue;
        }
        let list = if import::is_as_written(&path, file) { &mut changes.removed } else { &mut changes.kept };
        list.push(file.path.clone());
    }
    for list in [&mut changes.added, &mut changes.replaced, &mut changes.kept, &mut changes.removed] {
        list.sort();
    }
    let all = serde_json::to_vec(&(&entry.id, &entry.version, &changes))?;
    changes.digest = format!("{:x}", Sha256::digest(&all));
    Ok(changes)
}

/// The downloads of the mod whose [`changes`] the player is shown, until they answer.
static HELD: Mutex<Option<(String, Vec<File>)>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<(String, Vec<File>)>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the downloads of mod `id` for [`held_for`]; `None` lets go of what is kept.
pub fn hold(files: Option<(String, Vec<File>)>) {
    *held() = files;
}

/// The downloads of mod `entry` that were kept, where they still do in `dir` what was shown (`digest`).
pub fn held_for(entry: &Mod, dir: &Path, digest: &str) -> Result<Vec<File>> {
    const SINCE: &str = "[mod-since] This is no longer what was shown: nothing was written";
    let (_, files) = held().take().filter(|(id, _)| *id == entry.id).context(SINCE)?;
    let mut again = files.iter().map(File::try_clone);
    let now = changes(entry, dir, &mut |_| Ok(again.next().context("A file of the mod is missing")??))?;
    ensure!(now.digest == digest, SINCE);
    Ok(files)
}

/// [`write_mod`]; a mod that is off is on for the time of it, its files being replaced at their place, then off again.
pub fn install(entry: &Mod, dir: &Path, fetch: &mut dyn FnMut(&Asset) -> Result<File>) -> Result<Vec<String>> {
    let now = || load_manifest(dir).map(|manifest| status_of(entry, dir, &manifest));
    let off = now().ok().filter(|status| status.off);
    if let Some(status) = &off {
        switch::set(dir, &status.files, true)?;
    }
    let done = write_mod(entry, dir, fetch);
    if off.is_some() {
        switch::set(dir, &now()?.files, false)?;
    }
    done
}

/// Installs (or updates, or repairs) `entry` into `dir`, its files fetched by `fetch` (one temporary file per asset,
/// outside `dir`). Refused when a file of the mod has no checked SHA-256, before anything is fetched. Gives the files
/// of an earlier install it kept (changed since it was written) instead of deleting them.
fn write_mod(entry: &Mod, dir: &Path, fetch: &mut dyn FnMut(&Asset) -> Result<File>) -> Result<Vec<String>> {
    ensure!(!entry.withdrawn, "{} is no longer offered by the launcher", entry.name);
    ensure!(
        !entry.pending(),
        "{} has no checked SHA-256 yet: the launcher does not download it",
        entry.name
    );
    if dir.exists() {
        ensure!(dir.is_dir(), "{} is not a folder", dir.display());
    }
    let mut manifest = if dir.is_dir() { load_manifest(dir)? } else { Manifest { schema: 1, ..Manifest::default() } };
    let previous = manifest.mods.get(&entry.id).cloned();

    // 1. Every file downloaded and checked, outside the mods folder.
    let mut downloads = Vec::new();
    for asset in &entry.assets {
        downloads.push(check_download(asset, fetch(asset)?)?);
    }

    // 2. Where each file goes, and nothing the launcher did not write for this mod is replaced.
    let Layout { files: planned, settings_kept } = lay_out(entry, dir, &manifest, &mut downloads, false)?;

    // 3. Staged beside their place, inside the mods folder, then moved in.
    fs::create_dir_all(dir).with_context(|| format!("Creating {}", dir.display()))?;
    let root = fs::canonicalize(dir)?;
    let mut made: Vec<PathBuf> = Vec::new();
    let staged = (|| -> Result<Vec<(PathBuf, NamedTempFile, String, bool)>> {
        let mut staged = Vec::new();
        for (source, rel) in &planned {
            let setting = matches!(source, Source::Setting(_));
            for missing in missing_dirs(dir, rel) {
                fs::create_dir(dir.join(&missing)).with_context(|| format!("Creating {}", missing.display()))?;
                made.push(missing);
            }
            let parent = dir.join(rel).parent().map(Path::to_owned).unwrap_or_else(|| dir.to_owned());
            ensure!(
                within(&fs::canonicalize(&parent)?, &root),
                "{} leads out of the mods folder: nothing was written",
                slashed(rel)
            );
            let shown = slashed(rel);
            let (file, sha) = match *source {
                Source::Whole(at) => {
                    let file = &mut downloads[at].file;
                    file.seek(SeekFrom::Start(0))?;
                    stage(file, &parent, &shown)?
                }
                Source::Member(at, index) => {
                    let archive = downloads[at].archive.as_mut().context("The archive is gone")?;
                    stage(archive.by_index(index)?, &parent, &shown)?
                }
                Source::Setting(index) => stage(entry.settings[index].text.as_bytes(), &parent, &shown)?,
            };
            staged.push((rel.clone(), file, sha, setting));
        }
        Ok(staged)
    })();
    let staged = match staged {
        Ok(staged) => staged,
        Err(error) => {
            remove_empty(dir, &made);
            return Err(error);
        }
    };

    // 4. An update's files that the new version no longer has go, if unchanged.
    let new_paths: BTreeSet<String> = staged
        .iter()
        .map(|(rel, ..)| slashed(rel).to_lowercase())
        .chain(settings_kept.iter().map(|file| file.path.to_lowercase()))
        .collect();
    let mut kept = Vec::new();
    if let Some(previous) = &previous {
        for file in previous.files.iter().filter(|file| !new_paths.contains(&file.path.to_lowercase())) {
            kept.extend(delete_if_unchanged(dir, file)?);
        }
    }

    let mut written = Vec::new();
    for (rel, file, sha, setting) in staged {
        let target = dir.join(&rel);
        file.persist(&target).with_context(|| format!("Installing {}", target.display()))?;
        written.push(Written { path: slashed(&rel), sha256: sha, setting });
    }
    written.extend(settings_kept);
    let mut dirs: Vec<String> = previous.map(|installed| installed.dirs).unwrap_or_default();
    for folder in made.iter().map(|rel| slashed(rel)) {
        if !dirs.contains(&folder) {
            dirs.push(folder);
        }
    }
    manifest.schema = 1;
    let installed = Installed { version: entry.version.clone(), files: written, dirs, at: history::seconds_now(), imported: None };
    manifest.mods.insert(entry.id.clone(), installed);
    save_manifest(dir, &manifest)?;
    Ok(kept)
}

/// Deletes a file the launcher wrote while it still has those bytes; gives its path when it was kept.
fn delete_if_unchanged(dir: &Path, file: &Written) -> Result<Option<String>> {
    let target = place(dir, &safe_relative(&file.path)?);
    let meta = match fs::symlink_metadata(&target) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("Reading {}", target.display())),
    };
    if !meta.is_file() || file_hash(&target).is_none_or(|actual| !actual.eq_ignore_ascii_case(&file.sha256)) {
        return Ok(Some(file.path.clone()));
    }
    fs::remove_file(&target).with_context(|| format!("Deleting {}: is the game still running?", target.display()))?;
    Ok(None)
}

/// Removes the folders of `made` (relative to `dir`) that are empty, deepest first.
fn remove_empty(dir: &Path, made: &[PathBuf]) {
    let mut made = made.to_vec();
    made.sort_by_key(|rel| std::cmp::Reverse(rel.components().count()));
    for rel in made {
        let _ = fs::remove_dir(dir.join(rel));
    }
}

/// Removes what the launcher wrote for mod `id` in `dir`: its files still as written and then the folders it made
/// once they are empty. Gives the files it kept because they changed since.
pub fn remove(id: &str, dir: &Path) -> Result<Vec<String>> {
    let mut manifest = load_manifest(dir)?;
    let installed = manifest
        .mods
        .get(id)
        .cloned()
        .with_context(|| format!("{id} was not installed by the launcher: remove its files by hand"))?;
    let mut kept = Vec::new();
    for file in &installed.files {
        kept.extend(delete_if_unchanged(dir, file)?);
    }
    let made: Vec<PathBuf> = installed.dirs.iter().filter_map(|folder| safe_relative(folder).ok()).collect();
    remove_empty(dir, &made);
    manifest.mods.remove(id);
    save_manifest(dir, &manifest)?;
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn sha(bytes: &[u8]) -> String {
        hash(bytes).unwrap()
    }

    fn texts() -> Texts {
        let text = || "Sample".to_owned();
        Texts { en: text(), fr: text(), de: text(), es: text(), pt: text(), ru: text() }
    }

    pub(super) fn entry(id: &str, assets: Vec<Asset>) -> Mod {
        Mod {
            id: id.to_owned(),
            name: id.to_owned(),
            author: "someone".to_owned(),
            kind: Kind::Menu,
            version: "v1".to_owned(),
            repo: "https://github.com/someone/sample".to_owned(),
            licence: "MIT".to_owned(),
            pitch: texts(),
            description: texts(),
            key: None,
            keys: Vec::new(),
            latest: None,
            tried: None,
            waits: None,
            withdrawn: false,
            caution: None,
            needs: Vec::new(),
            settings: Vec::new(),
            assets,
        }
    }

    pub(super) fn file_asset(name: &str, body: &[u8], to: &str) -> Asset {
        Asset {
            name: name.to_owned(),
            url: format!("https://github.com/someone/sample/releases/download/v1/{name}"),
            size: body.len() as u64,
            sha256: sha(body),
            to: Some(to.to_owned()),
            files: Vec::new(),
        }
    }

    fn zip_bytes(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut out);
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for (name, body) in members {
                writer.start_file(*name, options).unwrap();
                writer.write_all(body).unwrap();
            }
            writer.finish().unwrap();
        }
        out.into_inner()
    }

    fn zip_asset(name: &str, body: &[u8], rules: &[(&str, &str)]) -> Asset {
        Asset {
            name: name.to_owned(),
            url: format!("https://github.com/someone/sample/releases/download/v1/{name}"),
            size: body.len() as u64,
            sha256: sha(body),
            to: None,
            files: rules.iter().map(|(from, to)| Rule { from: (*from).to_owned(), to: (*to).to_owned() }).collect(),
        }
    }

    /// A fetch that serves `files` by asset name from a temporary file, as the download does; counts its calls.
    pub(super) struct Served {
        files: BTreeMap<String, Vec<u8>>,
        calls: usize,
    }

    impl Served {
        pub(in crate::mods) fn new(files: &[(&str, &[u8])]) -> Self {
            Self { files: files.iter().map(|(name, body)| ((*name).to_owned(), body.to_vec())).collect(), calls: 0 }
        }

        pub(in crate::mods) fn fetch(&mut self) -> impl FnMut(&Asset) -> Result<File> + '_ {
            |asset| {
                self.calls += 1;
                let body = self.files.get(&asset.name).context("not served")?;
                let mut file = tempfile::tempfile()?;
                file.write_all(body)?;
                file.seek(SeekFrom::Start(0))?;
                Ok(file)
            }
        }
    }

    pub(super) fn listing(dir: &Path) -> Vec<String> {
        fn walk(root: &Path, at: &Path, out: &mut Vec<String>) {
            for item in fs::read_dir(at).unwrap().flatten() {
                let path = item.path();
                let rel = slashed(path.strip_prefix(root).unwrap());
                if path.is_dir() {
                    out.push(format!("{rel}/"));
                    walk(root, &path, out);
                } else {
                    out.push(rel);
                }
            }
        }
        let mut out = Vec::new();
        if dir.is_dir() {
            walk(dir, dir, &mut out);
        }
        out.sort();
        out
    }

    /// A mod that is off is known as such, stays off through an update, and is removed from where it is.
    #[test]
    fn a_mod_that_is_off_is_still_the_launchers() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let one = |body: &[u8], version: &str| Mod {
            version: version.into(),
            ..entry("sample", vec![file_asset("sample.dll", body, "sample.dll"), file_asset("s.txt", b"x", "sample/s.txt")])
        };
        let status = |mods: &Mod| report_for(std::slice::from_ref(mods), dir).unwrap().mods.remove(0);
        fs::write(dir.join("mine.asi"), b"by hand").unwrap();
        let (v1, v2) = (one(b"one", "v1"), one(b"two", "v2"));
        install(&v1, dir, &mut Served::new(&[("sample.dll", b"one"), ("s.txt", b"x")]).fetch()).unwrap();
        assert_eq!((status(&v1).files, status(&v1).off), (vec!["sample.dll".to_owned()], false));

        switch::set(dir, &status(&v1).files, false).unwrap();
        assert_eq!((status(&v1).state, status(&v1).off), (State::Installed, true));
        let others = report_for(std::slice::from_ref(&v1), dir).unwrap().others;
        assert_eq!(others.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(), ["mine.asi"]);

        install(&v2, dir, &mut Served::new(&[("sample.dll", b"two"), ("s.txt", b"x")]).fetch()).unwrap();
        assert_eq!((status(&v2).state, status(&v2).off), (State::Installed, true));
        assert_eq!(fs::read(dir.join("sample.dll.disabled")).unwrap(), b"two");
        assert!(!dir.join("sample.dll").exists());

        assert!(remove("sample", dir).unwrap().is_empty());
        assert_eq!(listing(dir), ["mine.asi"]);
    }

    /// A withdrawn mod is not listed and not installed; one installed before stays listed, and can be removed.
    #[test]
    fn a_withdrawn_mod_can_only_be_removed() {
        let temp = tempfile::tempdir().unwrap();
        let body = b"the mod";
        let offered = entry("sample", vec![file_asset("sample.dll", body, "sample.dll")]);
        let withdrawn = Mod { withdrawn: true, ..offered.clone() };
        let mut served = Served::new(&[("sample.dll", body)]);

        assert!(report_for(&[withdrawn.clone()], temp.path()).unwrap().mods.is_empty());
        let error = install(&withdrawn, temp.path(), &mut served.fetch()).unwrap_err();
        assert!(format!("{error:#}").contains("no longer offered"), "{error:#}");
        assert!(!temp.path().join("sample.dll").exists());

        install(&offered, temp.path(), &mut served.fetch()).unwrap();
        let status = &report_for(&[withdrawn.clone()], temp.path()).unwrap().mods[0];
        assert!(status.withdrawn);
        assert_eq!(status.state, State::Installed);
        remove("sample", temp.path()).unwrap();
        assert!(!temp.path().join("sample.dll").exists());
        assert!(report_for(&[withdrawn], temp.path()).unwrap().mods.is_empty());
    }

    #[test]
    fn the_shipped_catalogue_is_well_formed() {
        let mods = catalogue().expect("catalogue/mods.json parses");
        assert!(!mods.is_empty());
        let mut ids = BTreeSet::new();
        for entry in mods {
            assert!(ids.insert(entry.id.clone()), "{} twice", entry.id);
            assert!(!entry.id.starts_with(import::PREFIX), "{}: an imported mod's id", entry.id);
            assert!(
                entry.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "{}",
                entry.id
            );
            assert!(
                ["https://github.com/", "https://git.gtahub.st/"].iter().any(|host| entry.repo.starts_with(host)) && !entry.repo.ends_with('/'),
                "{}",
                entry.repo
            );
            assert!(entry.withdrawn || !entry.licence.trim().is_empty(), "{}: no licence", entry.id);
            let each = |t: &'static Texts| [("en", &t.en), ("fr", &t.fr), ("de", &t.de), ("es", &t.es), ("pt", &t.pt), ("ru", &t.ru)];
            for (lang, text) in each(&entry.description) {
                assert!(text.trim().len() > 20, "{} has no {lang} description", entry.id);
            }
            for (lang, text) in each(&entry.pitch) {
                let long = text.chars().count();
                assert!((8..=72).contains(&long), "{}: its {lang} pitch has {long} characters: {text}", entry.id);
                assert!(!text.trim_end().ends_with('.'), "{}: {lang} pitch ends with a full stop", entry.id);
            }
            // The page says why a mod waits, and which one the maintainers used: neither is left to guess.
            assert_eq!(entry.waits.is_some(), entry.pending(), "{}: a pending mod says why, and only it", entry.id);
            assert!(!(entry.pending() && entry.tried.is_some()), "{}: tried, and still pending", entry.id);
            for text in entry.key.iter().chain(&entry.tried).chain(&entry.keys).chain(&entry.latest) {
                assert!(!text.trim().is_empty() && text.len() < 32, "{}: {text:?}", entry.id);
            }
            assert!(entry.latest.as_ref() != Some(&entry.version), "{}: the one offered is the latest", entry.id);
            assert!(!entry.assets.is_empty(), "{}", entry.id);
            for asset in &entry.assets {
                let url = format!("{}/releases/download/{}/{}", entry.repo, entry.version, asset.name);
                assert_eq!(asset.url, url, "{}: the asset is the release file of the official repository", entry.id);
                assert!(asset.size > 0, "{}", asset.name);
                assert!(asset.sha256 == "pending" || is_sha256(&asset.sha256), "{}", asset.name);
                assert!(asset.sha256.bytes().all(|b| !b.is_ascii_uppercase()), "{}: lowercase hex", asset.name);
                if asset.is_archive() {
                    assert!(asset.to.is_none(), "{}", asset.name);
                    for rule in &asset.files {
                        if !rule.to.is_empty() {
                            safe_relative(&rule.to).unwrap();
                        }
                    }
                } else {
                    assert!(asset.files.is_empty(), "{}", asset.name);
                    safe_relative(asset.to.as_deref().expect("a plain file says where it goes")).unwrap();
                }
            }
            for need in &entry.needs {
                safe_relative(need).unwrap();
            }
            for setting in &entry.settings {
                safe_relative(&setting.to).unwrap();
                assert!(setting.text.ends_with('\n') && setting.text.len() < 1024, "{}: {}", entry.id, setting.to);
            }
        }
    }

    /// The layout of `docs/controls.example.ini`, which is the game's own, is all in [`OURS`].
    #[test]
    fn our_keys_are_those_the_game_reads() {
        let ini = include_str!("../../../docs/controls.example.ini");
        let options = ["profile", "vehicle_auto_center"];
        let mut read = 0;
        for line in ini.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with([';', '['])) {
            let (name, keys) = line.split_once('=').unwrap_or_else(|| panic!("{line}"));
            if options.contains(&name.trim()) {
                continue;
            }
            for key in keys.split(',').map(str::trim) {
                if key.eq_ignore_ascii_case("none") || key.parse::<f32>().is_ok() {
                    continue;
                }
                assert!(OURS.iter().any(|(own, _)| own.eq_ignore_ascii_case(key)), "{line}: {key} is not in OURS");
                read += 1;
            }
        }
        assert!(read > 30, "only {read} keys read");
        let own: BTreeSet<&str> = OURS.iter().map(|(key, _)| *key).collect();
        assert_eq!(own.len(), OURS.len(), "a key twice");
    }

    /// Every key a mod opens with is compared with ours. The keys below were looked at one by one and the page says
    /// them; one more fails here until it is given another key ([`Setting`]) or is looked at too.
    #[test]
    fn the_keys_a_mod_shares_with_mandy_are_known() {
        let known: [(&str, &[&str]); 8] = [
            ("vise", &["F4"]),
            ("vicehook", &["F4"]),
            // In a police car, an ambulance or a fire truck.
            ("vice-native-els", &["U", "Y"]),
            // While somebody is aimed at; U also with nobody aimed at, once somebody is marked.
            ("persistent-bodyguards", &["T", "G", "Y", "H", "U"]),
            ("nofilter", &["U"]),
            ("shiftworks", &["M", "T", "G", "R", "Ctrl", "F6", "F8"]),
            ("companion-pets", &["F6", "Mouse4", "Mouse5"]),
            // Its author gives no way to choose another one before the first game.
            ("worldsmith", &["F8"]),
        ];
        for entry in catalogue().unwrap().iter().filter(|entry| !entry.withdrawn) {
            for key in entry.key.iter().flat_map(|keys| keys.split(", ")) {
                let key = key.replace(' ', "");
                assert!(entry.keys.contains(&key), "{} opens with {key}, which its keys do not name", entry.id);
            }
            let shared: Vec<&str> = entry
                .keys
                .iter()
                .map(String::as_str)
                .filter(|key| OURS.iter().any(|(own, _)| own.eq_ignore_ascii_case(key)))
                .collect();
            let looked_at = known.iter().find(|(id, _)| *id == entry.id).map_or(&[][..], |(_, keys)| keys);
            assert_eq!(shared, looked_at, "{}: the keys it shares with Mandy", entry.id);
            assert!(!shared.contains(&"F1") && !shared.contains(&"F3"), "{}: one of our two main keys", entry.id);
        }
    }

    #[test]
    fn a_key_read_twice_is_said() {
        let temp = tempfile::tempdir().unwrap();
        let mut one = entry("one", vec![file_asset("one.dll", b"one", "one.dll")]);
        one.keys = vec!["F7".to_owned(), "F11".to_owned()];
        let mut two = entry("two", vec![file_asset("two.dll", b"two", "two.dll")]);
        two.keys = vec!["f11".to_owned()];
        let mods = [one, two];
        let ours = Clash { key: "F7".to_owned(), ours: Some(Use::FirstPerson), with: None };
        let said = |at: usize| report_for(&mods, temp.path()).unwrap().mods[at].clashes.clone();
        // Another mod only counts once it is in the folder.
        assert_eq!(said(0), [ours.clone()]);
        assert!(said(1).is_empty());
        fs::write(temp.path().join("two.dll"), b"two").unwrap();
        assert_eq!(said(0), [ours, Clash { key: "F11".to_owned(), ours: None, with: Some("two".to_owned()) }]);
        assert!(said(1).is_empty(), "one is not there");
    }

    /// What a plugin needs is brought by a mod of the catalogue.
    #[test]
    fn what_a_mod_needs_is_in_the_catalogue() {
        let mods = catalogue().unwrap();
        let brought: BTreeSet<String> = mods
            .iter()
            .filter(|entry| !entry.withdrawn)
            .flat_map(known_targets)
            .map(|rel| slashed(&rel).to_lowercase())
            .collect();
        for entry in mods.iter().filter(|entry| !entry.withdrawn && !entry.pending()) {
            for need in &entry.needs {
                assert!(brought.contains(&need.to_lowercase()), "{} needs {need}, which no mod brings", entry.id);
            }
        }
    }

    /// No other port of the game is named anywhere in the catalogue, URLs included: a mod whose name, repository or
    /// release file carries one is left out.
    #[test]
    fn the_catalogue_names_no_other_port() {
        let names = [concat!("la", "rp"), concat!("dar", "ner"), concat!("vic", "tory")];
        for entry in catalogue().unwrap() {
            let mut texts = vec![&entry.id, &entry.name, &entry.author, &entry.version, &entry.repo, &entry.licence];
            for t in [&entry.description, &entry.pitch] {
                texts.extend([&t.en, &t.fr, &t.de, &t.es, &t.pt, &t.ru]);
            }
            texts.extend(entry.needs.iter());
            texts.extend(entry.settings.iter().flat_map(|setting| [&setting.to, &setting.text]));
            for asset in &entry.assets {
                texts.push(&asset.name);
                texts.push(&asset.url);
                texts.extend(asset.to.iter());
                texts.extend(asset.files.iter().flat_map(|rule| [&rule.from, &rule.to]));
            }
            for text in texts {
                let lower = text.to_lowercase();
                for name in names {
                    assert!(!lower.contains(name), "{}: {text}", entry.id);
                }
            }
        }
    }

    #[test]
    fn a_mod_without_a_checked_hash_is_refused_before_any_download() {
        let temp = tempfile::tempdir().unwrap();
        let mut asset = file_asset("a.dll", b"abc", "a.dll");
        asset.sha256 = "pending".to_owned();
        let pending = entry("sample", vec![asset]);
        let mut served = Served::new(&[("a.dll", b"abc")]);
        let error = install(&pending, &temp.path().join("mods"), &mut served.fetch()).unwrap_err();
        assert!(error.to_string().contains("no checked SHA-256"), "{error}");
        assert_eq!(served.calls, 0);
        assert!(!temp.path().join("mods").exists());
        let status = report_for(&[pending], &temp.path().join("mods")).unwrap();
        assert!(status.mods[0].pending);
        assert_eq!(status.mods[0].state, State::NotInstalled);
    }

    /// The mods the launcher offered before a new one had to be tried in the game first. None of them is pending again:
    /// players have them. The page says which ones nobody here tried, and one that must go is withdrawn.
    const OFFERED: [&str; 13] = [
        "vicehook",
        "palmline",
        "vimenu",
        "fp-drivecam",
        "vicecam",
        "vicemon",
        "vice-native-els",
        "imz-map-editor",
        "persistent-bodyguards",
        "spotify-radio",
        "sumonoir-achievements",
        "local-achievements",
        "french-touch",
    ];

    /// Its phone camera listens on a port of the PC from the start: the launcher leaves it off.
    #[test]
    fn the_free_camera_comes_with_its_port_closed() {
        let camera = find("simple-camera").unwrap();
        assert!(camera.settings.iter().any(|s| s.text.contains("\n[Phone]\nEnabled=0\n")), "{:?}", camera.settings);
    }

    /// Every release file that can be installed was checked by the maintainers: its size and full SHA-256 are pinned.
    #[test]
    fn every_file_that_can_be_installed_has_its_size_and_sha256_pinned() {
        for id in OFFERED {
            assert!(!find(id).unwrap().pending(), "{id} is pending again");
        }
        for entry in catalogue().unwrap().iter().filter(|entry| !entry.pending()) {
            for asset in &entry.assets {
                assert!(asset.size > 0, "{}: no size", asset.name);
                assert_eq!(asset.sha256.len(), 64, "{}: {}", asset.name, asset.sha256);
                assert!(
                    asset.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                    "{}: {} is not 64 hexadecimal digits",
                    asset.name,
                    asset.sha256
                );
                assert!(!asset.pending(), "{}", asset.name);
            }
        }
    }

    #[test]
    fn a_plain_file_is_installed_where_the_catalogue_says_and_recorded() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let sample = entry("sample", vec![file_asset("core.dll", b"core", "sample/core.dll")]);
        let mut served = Served::new(&[("core.dll", b"core")]);
        assert!(install(&sample, &mods, &mut served.fetch()).unwrap().is_empty());
        assert_eq!(listing(&mods), ["launcher-mods.json", "sample/", "sample/core.dll"]);
        assert_eq!(fs::read(mods.join("sample/core.dll")).unwrap(), b"core");
        let manifest = load_manifest(&mods).unwrap();
        let installed = &manifest.mods["sample"];
        assert_eq!(installed.version, "v1");
        assert_eq!(
            installed.files,
            [Written { path: "sample/core.dll".to_owned(), sha256: sha(b"core"), setting: false }]
        );
        assert_eq!(installed.dirs, ["sample"]);
        assert_eq!(report_for(&[sample], &mods).unwrap().mods[0].state, State::Installed);
    }

    #[test]
    fn a_download_with_another_hash_or_size_writes_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let sample = entry("sample", vec![file_asset("a.dll", b"good", "a.dll")]);
        let mut served = Served::new(&[("a.dll", b"evil")]);
        let error = install(&sample, &mods, &mut served.fetch()).unwrap_err();
        assert!(format!("{error:#}").contains("SHA-256 mismatch"), "{error:#}");
        let mut served = Served::new(&[("a.dll", b"longer")]);
        let error = install(&sample, &mods, &mut served.fetch()).unwrap_err();
        assert!(error.to_string().contains("bytes"), "{error:#}");
        assert!(!mods.exists(), "nothing written, not even the folder");
    }

    #[test]
    fn archive_rules_take_files_and_folders_under_a_leading_folder() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let body = zip_bytes(&[
            ("Pack-1.0/README.txt", b"readme"),
            ("Pack-1.0/build/Tool.asi", b"tool"),
            ("Pack-1.0/data/props.txt", b"props"),
            ("Pack-1.0/data/maps/a.map", b"map"),
        ]);
        let sample =
            entry("tool", vec![zip_asset("Pack.zip", &body, &[("Tool.asi", "Tool.asi"), ("data/", "Tool/")])]);
        let mut served = Served::new(&[("Pack.zip", &body)]);
        install(&sample, &mods, &mut served.fetch()).unwrap();
        assert_eq!(
            listing(&mods),
            ["Tool.asi", "Tool/", "Tool/maps/", "Tool/maps/a.map", "Tool/props.txt", "launcher-mods.json"]
        );
    }

    #[test]
    fn an_archive_without_rules_is_unpacked_as_it_is() {
        let temp = tempfile::tempdir().unwrap();
        let body = zip_bytes(&[("a.dll", b"a"), ("a/data.txt", b"d")]);
        let sample = entry("whole", vec![zip_asset("whole.zip", &body, &[])]);
        let mut served = Served::new(&[("whole.zip", &body)]);
        install(&sample, temp.path(), &mut served.fetch()).unwrap();
        assert_eq!(listing(temp.path()), ["a.dll", "a/", "a/data.txt", "launcher-mods.json"]);
    }

    #[test]
    fn an_archive_missing_a_named_file_or_with_two_writes_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let body = zip_bytes(&[("x/Tool.asi", b"1"), ("y/Tool.asi", b"2")]);
        for (rules, said) in [(&[("Other.asi", "Other.asi")][..], "has no file"), (&[("Tool.asi", "")][..], "more than one")] {
            let sample = entry("tool", vec![zip_asset("Pack.zip", &body, rules)]);
            let mut served = Served::new(&[("Pack.zip", &body)]);
            let error = install(&sample, &mods, &mut served.fetch()).unwrap_err();
            assert!(error.to_string().contains(said), "{error:#}");
        }
        assert!(!mods.exists());
    }

    #[test]
    fn an_archive_member_leading_out_of_the_folder_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let body = zip_bytes(&[("ok.dll", b"ok"), ("../evil.dll", b"evil")]);
        let sample = entry("bad", vec![zip_asset("bad.zip", &body, &[])]);
        let mut served = Served::new(&[("bad.zip", &body)]);
        let error = install(&sample, &mods, &mut served.fetch()).unwrap_err();
        assert!(error.to_string().contains("leads out"), "{error:#}");
        assert!(!mods.exists());
        assert!(!temp.path().join("evil.dll").exists());
    }

    #[test]
    fn catalogue_paths_are_plain_relative_paths() {
        for bad in ["", "/a.dll", "\\a.dll", "C:/a.dll", "../a.dll", "a/../../b.dll", "a.dll:stream", "a/./b", "nul.", "a?.dll"]
        {
            assert!(safe_relative(bad).is_err(), "{bad}");
        }
        assert_eq!(safe_relative("a\\b/c.dll").unwrap(), Path::new("a").join("b").join("c.dll"));
    }

    #[test]
    fn a_file_put_there_by_hand_is_never_replaced() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("a.dll"), b"mine").unwrap();
        let sample = entry("sample", vec![file_asset("a.dll", b"theirs", "a.dll")]);
        assert_eq!(report_for(&[sample.clone()], temp.path()).unwrap().mods[0].state, State::ByHand);
        let mut served = Served::new(&[("a.dll", b"theirs")]);
        let error = install(&sample, temp.path(), &mut served.fetch()).unwrap_err();
        assert!(error.to_string().contains("did not put it there"), "{error:#}");
        assert_eq!(fs::read(temp.path().join("a.dll")).unwrap(), b"mine");
        assert_eq!(listing(temp.path()), ["a.dll"]);
    }

    #[test]
    fn another_mods_file_is_never_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let first = entry("first", vec![file_asset("hook.dll", b"one", "hook.dll")]);
        let second = entry("second", vec![file_asset("hook2.dll", b"two", "hook.dll")]);
        let mut served = Served::new(&[("hook.dll", b"one"), ("hook2.dll", b"two")]);
        install(&first, temp.path(), &mut served.fetch()).unwrap();
        let error = install(&second, temp.path(), &mut served.fetch()).unwrap_err();
        assert!(error.to_string().contains("another mod's file"), "{error:#}");
        assert_eq!(fs::read(temp.path().join("hook.dll")).unwrap(), b"one");
    }

    #[test]
    fn remove_deletes_only_what_the_launcher_wrote_and_still_has_its_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path();
        fs::write(mods.join("other.dll"), b"another mod").unwrap();
        let body = zip_bytes(&[("Tool.asi", b"tool"), ("Tool/settings.ini", b"a=1"), ("Tool/data.bin", b"data")]);
        let sample = entry("tool", vec![zip_asset("Tool.zip", &body, &[])]);
        let mut served = Served::new(&[("Tool.zip", &body)]);
        install(&sample, mods, &mut served.fetch()).unwrap();
        // The mod changes its settings and writes a log of its own in its folder.
        fs::write(mods.join("Tool/settings.ini"), b"a=2").unwrap();
        fs::write(mods.join("Tool/tool.log"), b"log").unwrap();
        assert_eq!(report_for(&[sample.clone()], mods).unwrap().mods[0].state, State::Changed);
        let kept = remove("tool", mods).unwrap();
        assert_eq!(kept, ["Tool/settings.ini"]);
        assert_eq!(listing(mods), ["Tool/", "Tool/settings.ini", "Tool/tool.log", "other.dll"]);
        // A whole archive names no file of its own: what the mod changed and left is not taken for an install.
        assert_eq!(report_for(&[sample], mods).unwrap().mods[0].state, State::NotInstalled);
        assert!(remove("tool", mods).is_err(), "no record left");
    }

    #[test]
    fn remove_takes_away_the_folders_it_made_once_empty() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let sample = entry("sample", vec![file_asset("core.dll", b"core", "deep/er/core.dll")]);
        let mut served = Served::new(&[("core.dll", b"core")]);
        install(&sample, &mods, &mut served.fetch()).unwrap();
        assert!(remove("sample", &mods).unwrap().is_empty());
        assert!(listing(&mods).is_empty(), "{:?}", listing(&mods));
    }

    #[test]
    fn an_update_replaces_the_files_and_drops_those_the_new_version_has_not() {
        let temp = tempfile::tempdir().unwrap();
        let old = entry("sample", vec![file_asset("a.dll", b"a1", "a.dll"), file_asset("b.dll", b"b1", "b.dll")]);
        let mut served = Served::new(&[("a.dll", b"a1"), ("b.dll", b"b1")]);
        install(&old, temp.path(), &mut served.fetch()).unwrap();
        let mut new = entry("sample", vec![file_asset("a2.dll", b"a2", "a.dll")]);
        new.version = "v2".to_owned();
        assert_eq!(report_for(&[new.clone()], temp.path()).unwrap().mods[0].state, State::Update);
        let mut served = Served::new(&[("a2.dll", b"a2")]);
        assert!(install(&new, temp.path(), &mut served.fetch()).unwrap().is_empty());
        assert_eq!(listing(temp.path()), ["a.dll", "launcher-mods.json"]);
        assert_eq!(fs::read(temp.path().join("a.dll")).unwrap(), b"a2");
        let status = &report_for(&[new], temp.path()).unwrap().mods[0];
        assert_eq!((status.state, status.installed_version.as_deref()), (State::Installed, Some("v2")));
    }

    #[test]
    fn a_missing_file_shows_as_changed_and_an_install_repairs_it() {
        let temp = tempfile::tempdir().unwrap();
        let sample = entry("sample", vec![file_asset("a.dll", b"a", "a.dll")]);
        let mut served = Served::new(&[("a.dll", b"a")]);
        install(&sample, temp.path(), &mut served.fetch()).unwrap();
        fs::remove_file(temp.path().join("a.dll")).unwrap();
        let status = &report_for(&[sample.clone()], temp.path()).unwrap().mods[0];
        assert_eq!((status.state, status.changed.as_slice()), (State::Changed, &["a.dll".to_owned()][..]));
        install(&sample, temp.path(), &mut served.fetch()).unwrap();
        assert_eq!(report_for(&[sample], temp.path()).unwrap().mods[0].state, State::Installed);
    }

    /// Settings come with the mod, are the player's afterwards, and go with it while nobody changed them.
    #[test]
    fn settings_are_written_once_and_are_the_players_afterwards() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path();
        let mut sample = entry("sample", vec![file_asset("a.dll", b"a1", "a.dll")]);
        sample.settings = vec![Setting { to: "a.toml".to_owned(), text: "auto_update = false\n".to_owned() }];
        let mut served = Served::new(&[("a.dll", b"a1")]);
        install(&sample, mods, &mut served.fetch()).unwrap();
        assert_eq!(listing(mods), ["a.dll", "a.toml", "launcher-mods.json"]);
        assert_eq!(fs::read(mods.join("a.toml")).unwrap(), b"auto_update = false\n");

        // Changed by the player: not a broken install, and the next version leaves it alone.
        fs::write(mods.join("a.toml"), b"volume = 3\n").unwrap();
        assert_eq!(report_for(&[sample.clone()], mods).unwrap().mods[0].state, State::Installed);
        let mut next = sample.clone();
        next.version = "v2".to_owned();
        next.assets = vec![file_asset("a.dll", b"a2", "a.dll")];
        let mut served = Served::new(&[("a.dll", b"a2")]);
        assert!(install(&next, mods, &mut served.fetch()).unwrap().is_empty());
        assert_eq!(fs::read(mods.join("a.toml")).unwrap(), b"volume = 3\n");
        assert_eq!(fs::read(mods.join("a.dll")).unwrap(), b"a2");
        assert_eq!(remove("sample", mods).unwrap(), ["a.toml"], "what the player changed stays");
        assert_eq!(listing(mods), ["a.toml"]);

        // The player's own file is there before the mod: never replaced, never deleted.
        install(&next, mods, &mut served.fetch()).unwrap();
        assert_eq!(fs::read(mods.join("a.toml")).unwrap(), b"volume = 3\n");
        assert!(remove("sample", mods).unwrap().is_empty());
        assert_eq!(listing(mods), ["a.toml"]);

        // Untouched, it goes with the mod.
        fs::remove_file(mods.join("a.toml")).unwrap();
        install(&next, mods, &mut served.fetch()).unwrap();
        assert!(remove("sample", mods).unwrap().is_empty());
        assert!(listing(mods).is_empty());
    }

    /// The Spotify mod replaces its own file with its newest release unless its settings say not to.
    #[test]
    fn a_mod_with_an_updater_of_its_own_comes_with_it_off() {
        let spotify = find("spotify-radio").unwrap();
        assert!(
            spotify.settings.iter().any(|s| s.to == "vi_radio.toml" && s.text.lines().any(|l| l == "auto_update = false")),
            "{:?}",
            spotify.settings
        );
    }

    /// The maintainers' check of the release files themselves, which are not in the repository: with
    /// `MANDY_MOD_FILES=<folder>` (the files anywhere in it, by their release names) every catalogue mod whose files are
    /// there is installed as a player's launcher does it, into `MANDY_MOD_INSTALLS=<folder>` (`<id>\mods`; a temporary
    /// folder without it). `MANDY_MOD_CATALOGUE=<file>` tries another catalogue than the shipped one. Nothing of a mod
    /// is run. `cargo test the_release_files_install_as_the_catalogue_says -- --ignored --nocapture`
    #[test]
    #[ignore = "needs the mods' release files"]
    fn the_release_files_install_as_the_catalogue_says() {
        fn find_files(dir: &Path, out: &mut Vec<PathBuf>) {
            for item in fs::read_dir(dir).unwrap().flatten() {
                let path = item.path();
                if path.is_dir() { find_files(&path, out) } else { out.push(path) }
            }
        }
        let mut files = Vec::new();
        find_files(&PathBuf::from(std::env::var_os("MANDY_MOD_FILES").expect("MANDY_MOD_FILES")), &mut files);
        let temp = tempfile::tempdir().unwrap();
        let into = std::env::var_os("MANDY_MOD_INSTALLS").map_or_else(|| temp.path().to_owned(), PathBuf::from);
        let text = std::env::var_os("MANDY_MOD_CATALOGUE")
            .map_or_else(|| CATALOGUE.to_owned(), |file| fs::read_to_string(file).unwrap());
        let mut failed = Vec::new();
        for entry in parse_catalogue(&text).unwrap().iter().filter(|entry| !entry.withdrawn) {
            let mut fetch = |asset: &Asset| -> Result<File> {
                files
                    .iter()
                    .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy() == asset.name.as_str()))
                    .find(|path| file_hash(path).is_some_and(|hash| hash == asset.sha256))
                    .with_context(|| format!("{} {} is not in the folder", asset.name, asset.sha256))
                    .and_then(|path| Ok(File::open(path)?))
            };
            let dir = into.join(&entry.id).join("mods");
            match install(entry, &dir, &mut fetch) {
                Ok(_) => println!("{} {}: {}", entry.id, entry.version, listing(&dir).join(" ")),
                Err(error) => failed.push(format!("{} {}: {error:#}", entry.id, entry.version)),
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn needs_name_the_files_missing_from_the_mods_folder() {
        let temp = tempfile::tempdir().unwrap();
        let mut plugin = entry("plugin", vec![file_asset("p.asi", b"p", "p.asi")]);
        plugin.needs = vec!["ViceHook.dll".to_owned()];
        assert_eq!(report_for(&[plugin.clone()], temp.path()).unwrap().mods[0].missing_needs, ["ViceHook.dll"]);
        fs::write(temp.path().join("ViceHook.dll"), b"hook").unwrap();
        assert!(report_for(&[plugin], temp.path()).unwrap().mods[0].missing_needs.is_empty());
    }

    /// What the player is shown before an update is what the update then does, and an update of something else since is refused.
    #[test]
    fn an_update_says_first_what_it_adds_replaces_keeps_and_removes() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let old = entry("sample", vec![
            file_asset("a.dll", b"one", "a.dll"),
            file_asset("a.ini", b"[a]\nx=1\n", "a.ini"),
            file_asset("old.txt", b"old", "old.txt"),
            file_asset("mine.txt", b"mine", "mine.txt"),
        ]);
        let given: &[(&str, &[u8])] = &[("a.dll", b"one"), ("a.ini", b"[a]\nx=1\n"), ("old.txt", b"old"), ("mine.txt", b"mine")];
        install(&old, dir, &mut Served::new(given).fetch()).unwrap();
        fs::write(dir.join("a.ini"), "[a]\nx=2\n").unwrap();
        fs::write(dir.join("mine.txt"), "changed").unwrap();
        let mut new = entry("sample", vec![
            file_asset("a.dll", b"two", "a.dll"),
            file_asset("a.ini", b"[a]\nx=3\n", "a.ini"),
            file_asset("b.txt", b"b", "b.txt"),
        ]);
        new.version = "v2".into();
        let given: &[(&str, &[u8])] = &[("a.dll", b"two"), ("a.ini", b"[a]\nx=3\n"), ("b.txt", b"b")];
        let look = || changes(&new, dir, &mut Served::new(given).fetch()).unwrap();
        for off in [false, true] {
            switch::set(dir, &["a.dll".to_owned()], !off).unwrap();
            let before = listing(dir);
            let seen = look();
            assert_eq!(listing(dir), before, "nothing is written");
            assert_eq!((&seen.added[..], &seen.replaced[..]), (&["b.txt".to_owned()][..], &["a.dll".to_owned()][..]), "off: {off}");
            assert_eq!((&seen.kept[..], &seen.removed[..]), (&["a.ini".to_owned(), "mine.txt".to_owned()][..], &["old.txt".to_owned()][..]));
        }

        let files = || new.assets.iter().map(Served::new(given).fetch()).collect::<Result<Vec<_>>>().unwrap();
        let seen = look();
        hold(Some(("sample".into(), files())));
        fs::write(dir.join("old.txt"), "changed meanwhile").unwrap();
        assert!(held_for(&new, dir, &seen.digest).unwrap_err().to_string().starts_with("[mod-since]"));
        assert!(held_for(&new, dir, &seen.digest).is_err(), "they are let go of");

        let seen = look();
        hold(Some(("sample".into(), files())));
        let mut held = held_for(&new, dir, &seen.digest).unwrap().into_iter();
        let kept = install(&new, dir, &mut |_| held.next().context("one more")).unwrap();
        assert_eq!(kept, ["old.txt", "mine.txt"]);
        assert_eq!(fs::read(dir.join("a.dll.disabled")).unwrap(), b"two");
        assert_eq!(fs::read_to_string(dir.join("a.ini")).unwrap(), "[a]\nx=2\n");
        assert!(dir.join("b.txt").is_file());
    }

    /// The page can offer to install ViceHook with the plugin that needs it.
    #[test]
    fn the_mods_that_bring_what_is_missing_are_named() {
        let temp = tempfile::tempdir().unwrap();
        let hook = entry("hook", vec![file_asset("ViceHook.dll", b"hook", "ViceHook.dll")]);
        let gone = Mod { withdrawn: true, ..entry("gone", vec![file_asset("ViceHook.dll", b"old", "ViceHook.dll")]) };
        let mut plugin = entry("plugin", vec![file_asset("p.asi", b"p", "p.asi")]);
        plugin.needs = vec!["vicehook.dll".to_owned(), "Nobody.dll".to_owned()];
        let entries = [gone, hook, plugin];
        let missing = |dir: &Path| {
            let report = report_for(&entries, dir).unwrap();
            report.mods.iter().find(|status| status.id == "plugin").unwrap().missing_mods.clone()
        };
        assert_eq!(missing(temp.path()), ["hook"]);
        fs::write(temp.path().join("ViceHook.dll"), b"hook").unwrap();
        assert!(missing(temp.path()).is_empty());
        // Off, it is there and brings nothing.
        switch::set(temp.path(), &["ViceHook.dll".to_owned()], false).unwrap();
        assert_eq!(missing(temp.path()), ["hook"]);
        let report = report_for(&entries, temp.path()).unwrap();
        let of = |id: &str| report.mods.iter().find(|status| status.id == id).unwrap();
        assert!(of("hook").off);
        assert_eq!(of("plugin").needs_mods, ["hook"], "what it runs on is named whether it is there or not");
        assert!(of("hook").needs_mods.is_empty());
    }

    #[test]
    fn a_broken_record_stops_every_change() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join(MANIFEST), b"{ not json").unwrap();
        let sample = entry("sample", vec![file_asset("a.dll", b"a", "a.dll")]);
        let mut served = Served::new(&[("a.dll", b"a")]);
        assert!(install(&sample, temp.path(), &mut served.fetch()).is_err());
        assert!(remove("sample", temp.path()).is_err());
        assert!(report_for(&[sample], temp.path()).is_err());
        assert_eq!(listing(temp.path()), [MANIFEST]);
    }

    #[test]
    fn a_record_naming_a_path_outside_the_folder_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        fs::create_dir_all(&mods).unwrap();
        fs::write(temp.path().join("victim.dll"), b"keep").unwrap();
        let manifest = r#"{"schema":1,"mods":{"x":{"version":"v1","files":[{"path":"../victim.dll","sha256":"0"}]}}}"#;
        fs::write(mods.join(MANIFEST), manifest).unwrap();
        assert!(remove("x", &mods).is_err());
        assert!(temp.path().join("victim.dll").is_file());
    }

    #[test]
    fn the_mods_folder_is_the_one_leonida_loads() {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("Mandy").join("bin");
        fs::create_dir_all(&bin).unwrap();
        assert_eq!(mods_dir(&bin), bin.join("mods"), "none yet: beside leonida.exe");
        fs::create_dir_all(temp.path().join("Mandy").join("mods")).unwrap();
        assert_eq!(mods_dir(&bin), temp.path().join("Mandy").join("mods"), "the one above, already there");
        fs::create_dir_all(bin.join("mods")).unwrap();
        assert_eq!(mods_dir(&bin), bin.join("mods"), "beside leonida.exe first");
    }

    /// A folder of the mods folder that is a junction to elsewhere is not written through.
    #[cfg(windows)]
    #[test]
    fn a_junction_in_the_mods_folder_is_not_written_through() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let outside = temp.path().join("outside");
        fs::create_dir_all(&mods).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let windows = |path: PathBuf| path.to_string_lossy().replace('/', "\\");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J", &windows(mods.join("link")), &windows(outside.clone())])
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        let sample = entry("sample", vec![file_asset("a.dll", b"a", "link/a.dll")]);
        let mut served = Served::new(&[("a.dll", b"a")]);
        let error = install(&sample, &mods, &mut served.fetch()).unwrap_err();
        assert!(error.to_string().contains("leads out"), "{error:#}");
        assert!(listing(&outside).is_empty());
    }
}
