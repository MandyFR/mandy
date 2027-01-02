//! A mod the player brings from elsewhere: a `.dll` or `.asi`, the folder of a Lua mod, or a `.zip` that holds one.
//!
//! What is given comes from anywhere, and what goes in the mods folder runs with the game. So:
//! - It is looked at first ([`look`]): what is in it, where each file would go, and whether it can go there at all.
//!   Nothing is written, unpacked on disk or run for that; the player then says yes or no.
//! - The yes is for what was shown. [`import`] looks again and stops when anything is not the same, and every byte it
//!   writes is hashed on the way and compared with what was looked at.
//! - No file that is there and is not this mod's is ever replaced, whoever put it there.
//! - All of it goes in, or nothing: what was moved goes back when a step fails. The launcher's record is written before
//!   the first file moves, so one that is stopped halfway still knows every file as its own.
//!
//! An imported mod is in the same record as the catalogue's ([`MANIFEST`]), under an id that starts with [`PREFIX`]:
//! it is turned off, kept in the profiles and removed the same way.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    io::{Read, Seek},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use super::{
    Installed, MANIFEST, MAX_MEMBER, Manifest, Mod, Written, file_hash, history::seconds_now, is_there, known_targets, load_manifest,
    missing_dirs, pe, place, remove_empty, safe_relative, save_manifest, slashed, stage, switch, within,
};
use crate::selfinstall::numbers_in;

/// What the id of an imported mod starts with; no mod of the catalogue has one that does.
pub const PREFIX: &str = "import-";

/// The most files a mod can have, and the most they can weigh: a mod with its textures is well under both.
const MOST_FILES: usize = 4096;
const MOST_BYTES: u64 = 1024 * 1024 * 1024;
/// How deep a given folder is read.
const DEEPEST: usize = 16;
const LONGEST_PATH: usize = 180;
/// A zip of more than this that is over [`BOMB_RATIO`] times its own size was made to fill the disk.
const BOMB_BYTES: u64 = 64 * 1024 * 1024;
const BOMB_RATIO: u64 = 100;
/// The largest `mod.json` read.
const MOST_JSON: u64 = 64 * 1024;

/// Files that are run by themselves: a mod is loaded by the game, so none of them is ever put there.
const PROGRAMS: [&str; 17] = [
    "exe", "com", "scr", "pif", "msi", "msix", "bat", "cmd", "ps1", "vbs", "vbe", "wsf", "hta", "lnk", "reg", "cpl", "jar",
];
/// Archives the launcher does not open.
const ARCHIVES: [&str; 9] = ["rar", "7z", "tar", "gz", "tgz", "xz", "bz2", "zst", "cab"];
/// What a mod is made of, as opposed to its settings and its data: a newer version always replaces it.
const CODE: [&str; 6] = ["dll", "asi", "lua", "luau", "cs", "py"];
/// A mod works without them, or makes them again.
const SETTINGS: [&str; 10] = ["ini", "cfg", "conf", "toml", "json", "xml", "yaml", "yml", "txt", "log"];
/// The texts that come with a mod for the player, not for the mod.
const PAPERS: [&str; 13] = [
    "readme", "read me", "lisezmoi", "license", "licence", "copying", "notice", "changelog", "changes", "credits", "install",
    "installation", "instructions",
];
const PAPER_KINDS: [&str; 9] = ["", "md", "txt", "pdf", "html", "htm", "rtf", "url", "nfo"];
/// Libraries of Windows that others take the name of: such a file goes beside a program, to stand in for Windows' own.
const WINDOWS_FILES: [&str; 26] = [
    "bcrypt.dll", "d3d10.dll", "d3d11.dll", "d3d12.dll", "d3d12core.dll", "d3d9.dll", "dbghelp.dll", "dinput8.dll",
    "dsound.dll", "dxgi.dll", "kernel32.dll", "ntdll.dll", "opengl32.dll", "user32.dll", "version.dll", "wininet.dll",
    "winhttp.dll", "winmm.dll", "ws2_32.dll", "wtsapi32.dll", "xaudio2_9.dll", "xinput1_1.dll", "xinput1_2.dll",
    "xinput1_3.dll", "xinput1_4.dll", "xinput9_1_0.dll",
];
/// The Lua mods inside leonida.exe (`crates/leonida-lua/src/files.rs`): a folder of the same name takes their place.
const BUILT_IN_LUA: [&str; 2] = ["autopilot", "speedometer"];

/// Why what was given is not imported: the page says it in the player's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// More than one mod: the launcher takes one at a time.
    Several,
    /// An archive that is not a `.zip`.
    Archive,
    /// It cannot be read: damaged, or packed in a way the launcher does not know.
    Damaged,
    Password,
    Program,
    Installer,
    /// The mod is in an archive inside the archive.
    Nested,
    Nothing,
    /// A name that leads out of the folder, or that Windows does not take.
    Path,
    Link,
    Bomb,
    TooBig,
    /// Two files for one place.
    Twice,
    /// Not a library the game can load.
    NotLoadable,
    /// Its `mod.json` cannot be read, or its script is not there.
    LuaManifest,
    /// Mandy itself: the window hands it to the update by zip.
    Mandy,
    MandyFile,
    WindowsFile,
    /// The place is another mod's.
    OtherMod,
    /// The mod is there already, put there by hand.
    ByHand,
    /// Another file is at the place.
    InTheWay,
    /// It is in the mods folder itself.
    AlreadyThere,
    /// It runs on a file that is missing.
    Host,
    /// It runs on a mod that is off.
    HostOff,
}

/// A mod of the catalogue the page can show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Listed {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Refusal {
    pub why: Why,
    /// The file it is about.
    pub file: String,
    /// The mod whose file it is ([`Why::OtherMod`]).
    pub owner: Option<String>,
    /// The catalogue's mod that brings what is missing ([`Why::Host`]).
    pub listed: Option<Listed>,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "This cannot be imported ({:?}): {}", self.why, self.file)
    }
}

impl std::error::Error for Refusal {}

fn refuse(why: Why, file: impl Into<String>) -> anyhow::Error {
    // A name in a zip can be of any length.
    let file = file.into().chars().take(LONGEST_PATH).collect();
    Refusal { why, file, owner: None, listed: None }.into()
}

/// A character that shows nothing or turns the text around it: with one, `exe.dll` is not what it looks like.
fn misleads(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// What happens to a file of the mod.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    New,
    /// It takes the place of this mod's own, of an earlier version.
    Replaced,
    /// The one that is there stays: the player's settings.
    Kept,
}

#[derive(Clone, Debug, Serialize)]
pub struct Shown {
    pub to: String,
    pub size: u64,
    pub change: Change,
}

/// The version that is there and leaves.
#[derive(Clone, Debug, Serialize)]
pub struct Earlier {
    #[serde(skip)]
    pub id: String,
    pub name: String,
    pub version: String,
}

/// What the player is shown before they say yes.
#[derive(Clone, Debug, Serialize)]
pub struct Look {
    pub name: String,
    /// Empty when the mod does not say it.
    pub version: String,
    /// The name of the file or folder that was given.
    pub from: String,
    pub folder: PathBuf,
    pub files: Vec<Shown>,
    /// What is in there and is not put in the mods folder: programs, and the texts that come with the mod.
    pub left: Vec<String>,
    pub replaces: Option<Earlier>,
    /// Files of that version the new one no longer has: gone with it, and those that stay because they were changed.
    pub removed: Vec<String>,
    pub stays: Vec<String>,
    /// The catalogue has a file of this mod that was checked.
    pub listed: Option<Listed>,
    /// Names what was looked at: [`import`] does this and nothing else.
    pub digest: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Answer {
    Ready { look: Look },
    Refused { refusal: Refusal },
}

/// What the record keeps of an imported mod besides its files.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub name: String,
    /// The name of the file or folder it came in; empty for one the player had put there by hand.
    #[serde(default)]
    pub from: String,
    /// The mods of the folder it runs on (their files).
    #[serde(default)]
    pub needs: Vec<String>,
}

/// An imported mod, as the page lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub id: String,
    pub name: String,
    pub version: String,
    pub from: String,
    pub size: u64,
    /// The files the game loads it by: they can be turned off.
    pub files: Vec<String>,
    pub off: bool,
    /// Its files that are missing, or whose code is no longer the one that was imported.
    pub changed: Vec<String>,
    pub needs: Vec<String>,
    /// What it runs on that is missing, or off.
    pub missing_needs: Vec<String>,
    /// All its files: the page's search looks in them.
    pub parts: Vec<String>,
}

/// Where leonida.exe is and what is around it.
pub struct Around<'a> {
    /// The mods folder.
    pub dir: &'a Path,
    pub exe_dir: &'a Path,
    /// The folders the game loads mods from.
    pub loaded: Vec<PathBuf>,
    /// Whether Windows has this library; `None` where it cannot be known (Linux: the game runs in Proton).
    pub system: fn(&str) -> Option<bool>,
    pub catalogue: &'a [Mod],
}

impl<'a> Around<'a> {
    pub fn new(dir: &'a Path, exe_dir: &'a Path, catalogue: &'a [Mod]) -> Self {
        let local = std::env::var_os("LOCALAPPDATA").map(|local| PathBuf::from(local).join("leonida").join("mods"));
        let loaded = [exe_dir.parent().map(|above| above.join("mods")), Some(exe_dir.join("mods")), local];
        Self { dir, exe_dir, loaded: loaded.into_iter().flatten().collect(), system: on_this_pc, catalogue }
    }
}

#[cfg(windows)]
fn on_this_pc(library: &str) -> Option<bool> {
    let system = PathBuf::from(std::env::var_os("SystemRoot")?);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut places = [system.join("System32"), system].into_iter().chain(std::env::split_paths(&path));
    Some(places.any(|place| place.is_absolute() && place.join(library).is_file()))
}

#[cfg(not(windows))]
fn on_this_pc(_: &str) -> Option<bool> {
    None
}

// ------------------------------------------------------------------------------------------------ what was given

enum Body {
    Disk(PathBuf),
    /// Its index in the zip.
    Member(usize),
}

struct Item {
    /// Its path in what was given, with `/`.
    path: String,
    size: u64,
    body: Body,
}

struct Given {
    /// The name of the file or folder.
    name: String,
    items: Vec<Item>,
    zip: Option<ZipArchive<File>>,
    /// The size of the zip; 0 for files and folders.
    packed: u64,
}

fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn extension(path: &str) -> String {
    last(path).rsplit_once('.').map(|(_, end)| end.to_lowercase()).unwrap_or_default()
}

fn is(path: &str, kinds: &[&str]) -> bool {
    kinds.contains(&extension(path).as_str())
}

pub(super) fn is_code(path: &str) -> bool {
    is(path, &CODE) || switch::loadable(path)
}

/// A file of the kind a mod keeps its settings in.
pub(super) fn is_setting(path: &str) -> bool {
    is(path, &SETTINGS) && !is_code(path)
}

/// A name the launcher gives a mod that is off: in what is given, it would be taken for one.
pub(super) fn is_parked(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(name, _)| is(path, &["disabled", "off"]) && switch::loadable(name))
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A path inside what was given, as plain names; one that leads out of it, or that Windows would read as something else,
/// refuses the whole.
fn plain(path: &str) -> Result<String> {
    safe_relative(path)
        .ok()
        .map(|rel| slashed(&rel))
        .filter(|rel| rel.len() <= LONGEST_PATH && !rel.contains(misleads) && rel.split('/').all(switch::safe_name))
        .ok_or_else(|| refuse(Why::Path, path))
}

/// The files a system leaves in every folder and archive.
fn is_litter(path: &str) -> bool {
    let name = last(path).to_lowercase();
    path.split('/').any(|part| part.eq_ignore_ascii_case("__MACOSX"))
        || name.starts_with("._")
        || [".ds_store", "thumbs.db", "desktop.ini"].contains(&name.as_str())
}

fn is_installer(path: &str) -> bool {
    let name = last(path).to_lowercase();
    is(path, &["msi", "msix"]) || (is(path, &["exe"]) && ["setup", "install"].iter().any(|word| name.contains(word)))
}

fn runs_by_itself(path: &str) -> anyhow::Error {
    refuse(if is_installer(path) { Why::Installer } else { Why::Program }, path)
}

impl Given {
    fn open(paths: &[PathBuf], mods: &Path) -> Result<Self> {
        let first = paths.first().context("Nothing was given")?;
        let name = file_name(first);
        let in_mods = |path: &PathBuf| match (fs::canonicalize(path), fs::canonicalize(mods)) {
            (Ok(path), Ok(mods)) => within(&path, &mods),
            _ => false,
        };
        if paths.iter().any(in_mods) {
            return Err(refuse(Why::AlreadyThere, name));
        }
        if let [path] = paths
            && fs::metadata(path).with_context(|| format!("Reading {}", path.display()))?.is_file()
        {
            if is(&name, &["zip"]) {
                return Self::unzip(path, name);
            }
            if is(&name, &PROGRAMS) {
                return Err(runs_by_itself(&name));
            }
            if is(&name, &ARCHIVES) {
                return Err(refuse(Why::Archive, name));
            }
            if !switch::native(&name) && !is(&name, &["luau"]) {
                return Err(refuse(Why::Nothing, name));
            }
        }
        let mut given = Self { name, items: Vec::new(), zip: None, packed: 0 };
        for path in paths {
            let rel = plain(&file_name(path))?;
            let meta = fs::metadata(path).with_context(|| format!("Reading {}", path.display()))?;
            if meta.is_dir() {
                given.walk(path, &rel, 0)?;
            } else if is(&rel, &["zip"]) || is(&rel, &ARCHIVES) {
                return Err(refuse(Why::Several, rel));
            } else {
                given.items.push(Item { path: rel, size: meta.len(), body: Body::Disk(path.clone()) });
            }
        }
        Ok(given)
    }

    /// Reads folder `at`. A link in it is refused, never followed: it can lead anywhere on the PC.
    fn walk(&mut self, at: &Path, rel: &str, depth: usize) -> Result<()> {
        if depth >= DEEPEST {
            return Err(refuse(Why::TooBig, &self.name));
        }
        for entry in fs::read_dir(at).with_context(|| format!("Reading {}", at.display()))? {
            let entry = entry?;
            let shown = format!("{rel}/{}", entry.file_name().to_string_lossy());
            // Of the entry itself: a link's, not those of where it leads.
            let meta = entry.metadata()?;
            if !meta.is_dir() && !meta.is_file() || meta.is_symlink() {
                return Err(refuse(Why::Link, shown));
            }
            ensure!(entry.file_name().to_str().is_some(), refuse(Why::Path, shown));
            let path = plain(&shown)?;
            if meta.is_dir() {
                self.walk(&entry.path(), &path, depth + 1)?;
            } else if self.items.len() >= MOST_FILES {
                return Err(refuse(Why::TooBig, &self.name));
            } else {
                self.items.push(Item { path, size: meta.len(), body: Body::Disk(entry.path()) });
            }
        }
        Ok(())
    }

    fn unzip(path: &Path, name: String) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("Opening {}", path.display()))?;
        let packed = file.metadata()?.len();
        if packed > MOST_BYTES {
            return Err(refuse(Why::TooBig, name));
        }
        let mut start = Vec::new();
        file.by_ref().take(6).read_to_end(&mut start)?;
        file.rewind()?;
        if start.starts_with(b"Rar!") || start.starts_with(b"7z\xbc\xaf") {
            return Err(refuse(Why::Archive, name));
        }
        let mut zip = ZipArchive::new(file).map_err(|_| refuse(Why::Damaged, &name))?;
        if zip.len() > MOST_FILES * 2 {
            return Err(refuse(Why::TooBig, name));
        }
        let mut items = Vec::new();
        for index in 0..zip.len() {
            // What the zip's own list says of it: nothing is unpacked yet.
            let entry = zip.by_index_raw(index).map_err(|_| refuse(Why::Damaged, &name))?;
            let listed = entry.name().trim_start_matches("./");
            if listed.is_empty() && entry.is_dir() {
                continue;
            }
            let path = plain(listed)?;
            // Links, devices and pipes, as an archive made on Linux or a Mac can hold.
            let kind = entry.unix_mode().unwrap_or(0) & 0o170_000;
            if entry.is_symlink() || !matches!(kind, 0 | 0o100_000 | 0o040_000) {
                return Err(refuse(Why::Link, path));
            }
            if entry.encrypted() {
                return Err(refuse(Why::Password, name));
            }
            if entry.is_file() {
                items.push(Item { path, size: entry.size(), body: Body::Member(index) });
            }
        }
        let given = Self { name, items, zip: Some(zip), packed };
        given.check_total(given.items.iter().fold(0, |sum: u64, item| sum.saturating_add(item.size)))?;
        Ok(given)
    }

    fn check_total(&self, total: u64) -> Result<()> {
        if self.zip.is_some() && total > BOMB_BYTES && total / self.packed.max(1) > BOMB_RATIO {
            return Err(refuse(Why::Bomb, &self.name));
        }
        if total > MOST_BYTES {
            return Err(refuse(Why::TooBig, &self.name));
        }
        Ok(())
    }

    fn reader(&mut self, index: usize) -> Result<Box<dyn Read + '_>> {
        let item = &self.items[index];
        Ok(match (&item.body, &mut self.zip) {
            (Body::Disk(path), _) => Box::new(File::open(path).with_context(|| format!("Opening {}", path.display()))?),
            (Body::Member(member), Some(zip)) => {
                Box::new(zip.by_index(*member).map_err(|_| refuse(Why::Damaged, &item.path))?)
            }
            (Body::Member(_), None) => bail!("The archive is gone"),
        })
    }

    /// All of file `index`, `most` bytes at the most.
    fn bytes(&mut self, index: usize, most: u64) -> Result<Vec<u8>> {
        let path = self.items[index].path.clone();
        let mut bytes = Vec::new();
        self.reader(index)?.take(most + 1).read_to_end(&mut bytes).map_err(|_| refuse(Why::Damaged, &path))?;
        if bytes.len() as u64 > most {
            return Err(refuse(Why::TooBig, path));
        }
        Ok(bytes)
    }

    /// The SHA-256 of file `index` and its size, by its bytes: what a zip says of them is not taken for granted.
    fn digest(&mut self, index: usize) -> Result<(String, u64)> {
        let path = self.items[index].path.clone();
        let mut sha = Sha256::new();
        let size = std::io::copy(&mut self.reader(index)?.take(MAX_MEMBER + 1), &mut sha)
            .map_err(|_| refuse(Why::Damaged, &path))?;
        if size > MAX_MEMBER {
            return Err(refuse(Why::TooBig, path));
        }
        Ok((format!("{:x}", sha.finalize()), size))
    }
}

// ------------------------------------------------------------------------------------------------- the mod in it

/// The mod found in what was given.
struct Found {
    name: String,
    version: String,
    /// The files that go in, by their index, and their place in the mods folder.
    taken: Vec<(usize, String)>,
    left: Vec<String>,
    /// What replaces the bytes of a file: the `mod.json` of a Lua mod that comes off, once it is on.
    rewritten: HashMap<usize, Vec<u8>>,
}

struct LuaMod {
    /// Its folder in what was given; empty when its files are at the top.
    folder: String,
    json: serde_json::Map<String, Value>,
    index: usize,
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn depth(folder: &str) -> usize {
    if folder.is_empty() { 0 } else { folder.matches('/').count() + 1 }
}

/// `path` as seen from `folder`; none when it is not in it.
fn seen_from<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    if folder.is_empty() { Some(path) } else { path.strip_prefix(folder)?.strip_prefix('/') }
}

/// The name of a file without its extension.
fn stem(path: &str) -> &str {
    let name = last(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// The Lua mods in it: each `mod.json` that names a script. Others are the data of something else.
fn lua_mods_in(given: &mut Given) -> Vec<LuaMod> {
    let manifests: Vec<usize> = (0..given.items.len())
        .filter(|index| {
            let path = &given.items[*index].path;
            last(path).eq_ignore_ascii_case("mod.json") && !is_litter(path)
        })
        .collect();
    let mut out = Vec::new();
    for index in manifests {
        let Ok(bytes) = given.bytes(index, MOST_JSON) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        if let Ok(Value::Object(json)) = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            && json.contains_key("script")
        {
            out.push(LuaMod { folder: parent(&given.items[index].path).to_owned(), json, index });
        }
    }
    out
}

/// What a mod of VISE's is made of, beside its library: the game's files it stands in for lie in `mods`.
const VISE_FOLDERS: [&str; 4] = ["plugins", "scripts", "profiles", "mods"];
/// VISE itself, as its authors pack it, without the library that stands in for one of Windows' (the game starts it) and without the plugin that makes a
/// gamepad of the keyboard and the mouse (Mandy does that itself: every key would count twice).
const VISE_ITSELF: [&str; 4] = ["vise_core.dll", "vicehook.dll", "vise.ini", "vise-bundle.json"];
const VISE_KEYS: &str = "plugins/vise-mnk.asi";
/// What a plugin of VISE's exports.
const VISE_PLUGIN: &[u8] = b"vise_plugin_init\0";

/// The folder of the archive that stands for VISE's own: `plugins` with a plugin or `scripts` with a script is in it. None where a mod for the game itself is
/// as high.
fn vise_root(given: &Given) -> Option<String> {
    let paths = || given.items.iter().map(|item| item.path.as_str()).filter(|path| !is_litter(path));
    let root = paths()
        .filter_map(|path| {
            let (folder, file) = path.rsplit_once('/')?;
            let wanted = if is(file, &["asi"]) { "plugins" } else if is(file, &["luau"]) { "scripts" } else { return None };
            let mut parts: Vec<&str> = folder.split('/').collect();
            let at = parts.iter().position(|part| part.eq_ignore_ascii_case(wanted))?;
            parts.truncate(at);
            Some(parts.join("/"))
        })
        .min_by_key(|root| depth(root))?;
    let itself = paths().any(|path| seen_from(path, &root).is_some_and(|name| name.eq_ignore_ascii_case(VISE_ITSELF[0])));
    let others = paths().any(|path| switch::native(last(path)) && depth(parent(path)) <= depth(&root));
    (itself || !others).then_some(root)
}

fn vise_mod(given: &Given, root: &str) -> Result<Found> {
    let itself = given.items.iter().any(|item| seen_from(&item.path, root).is_some_and(|name| name.eq_ignore_ascii_case(VISE_ITSELF[0])));
    let (mut taken, mut left) = (Vec::new(), Vec::new());
    for (index, item) in given.items.iter().enumerate().filter(|(_, item)| !is_litter(&item.path)) {
        let goes = |to: &str| match to.split_once('/') {
            Some((folder, _)) => VISE_FOLDERS.iter().any(|known| folder.eq_ignore_ascii_case(known)) && !(itself && to.eq_ignore_ascii_case(VISE_KEYS)),
            None => itself && VISE_ITSELF.iter().any(|known| to.eq_ignore_ascii_case(known)),
        };
        match seen_from(&item.path, root).filter(|to| goes(to) && !is(to, &PROGRAMS) && !is_parked(&format!("{}{to}", switch::VISE))) {
            Some(to) => taken.push((index, format!("{}{to}", switch::VISE))),
            None => left.push(item.path.clone()),
        }
    }
    let first = |plugin: bool| taken.iter().map(|(_, to)| to).find(|to| switch::of_vise(to) && is(to, &["asi"]) == plugin);
    let name = if itself { Some("VISE") } else { first(true).or_else(|| first(false)).map(|to| stem(to)) };
    let name = name.ok_or_else(|| nothing_in(given))?.to_owned();
    Ok(Found { name, version: String::new(), taken, left, rewritten: HashMap::new() })
}

/// Scripts alone (`.luau`), which run on VISE, or on the other loader's script plugin where only that one is there: that one takes them from the mods folder.
fn scripts(given: &Given, around: &Around) -> Option<Result<Found>> {
    let scripts = || given.items.iter().filter(|item| !is_litter(&item.path) && is(&item.path, &["luau"]));
    let root = scripts().map(|item| parent(&item.path)).min_by_key(|root| depth(root))?.to_owned();
    let to_vise = around.dir.join(switch::VISE_CORE).is_file() || !around.dir.join("ViceLuau.asi").is_file();
    let to = if to_vise { "vise/scripts/" } else { "" };
    let (mut taken, mut left) = (Vec::new(), Vec::new());
    for (index, item) in given.items.iter().enumerate().filter(|(_, item)| !is_litter(&item.path)) {
        match seen_from(&item.path, &root) {
            Some(name) if !is(name, &PROGRAMS) && (name.contains('/') || !is_paper(name)) => taken.push((index, format!("{to}{name}"))),
            _ => left.push(item.path.clone()),
        }
    }
    let name = scripts().find(|item| parent(&item.path) == root).map(|item| stem(&item.path).to_owned())?;
    Some(Ok(Found { name, version: String::new(), taken, left, rewritten: HashMap::new() }))
}

/// Finds the mod and says where each of its files goes. The game loads the `.dll` and `.asi` files that are right in the
/// mods folder, and the Lua mods of its folders: what is highest in the archive goes there, with all that is beside it.
fn find(given: &mut Given, around: &Around) -> Result<Found> {
    if given.items.iter().any(|item| last(&item.path).eq_ignore_ascii_case("leonida.exe")) {
        return Err(refuse(Why::Mandy, &given.name));
    }
    if let Some(setup) = given.items.iter().find(|item| is_installer(&item.path) && depth(parent(&item.path)) <= 1) {
        return Err(refuse(Why::Installer, &setup.path));
    }
    if let Some(root) = vise_root(given) {
        return vise_mod(given, &root);
    }
    let lua = lua_mods_in(given);
    // The folder of the archive that stands for the mods folder, and whether that is for a `.dll` or `.asi`.
    let mut roots: Vec<(String, bool)> = given
        .items
        .iter()
        .filter(|item| !is_litter(&item.path) && switch::native(last(&item.path)))
        .map(|item| (parent(&item.path).to_owned(), true))
        .collect();
    roots.extend(lua.iter().map(|found| (parent(&found.folder).to_owned(), false)));
    let Some(highest) = roots.iter().map(|(root, _)| depth(root)).min() else {
        return scripts(given, around).unwrap_or_else(|| Err(nothing_in(given)));
    };
    roots.retain(|(root, _)| depth(root) == highest);
    let root = roots[0].0.clone();
    if roots.iter().any(|(other, _)| *other != root) {
        return Err(refuse(Why::Several, &given.name));
    }
    if roots.iter().any(|(_, native)| *native) { native_mod(given, &root) } else { lua_mod(given, &lua, &root) }
}

/// Why there is no mod in it.
fn nothing_in(given: &Given) -> anyhow::Error {
    let first = |wanted: &dyn Fn(&str) -> bool| given.items.iter().map(|item| &item.path).find(|path| wanted(path.as_str()));
    if let Some(manifest) = first(&|path| last(path).eq_ignore_ascii_case("mod.json")) {
        refuse(Why::LuaManifest, manifest)
    } else if let Some(archive) = first(&|path| is(path, &["zip"]) || is(path, &ARCHIVES)) {
        refuse(Why::Nested, archive)
    } else if let Some(program) = first(&|path| is(path, &PROGRAMS)) {
        runs_by_itself(program)
    } else {
        refuse(Why::Nothing, &given.name)
    }
}

fn is_paper(path: &str) -> bool {
    let name = stem(path).to_lowercase();
    let named = |paper: &&str| name.strip_prefix(*paper).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric));
    PAPERS.iter().any(named) && is(path, &PAPER_KINDS)
}

fn native_mod(given: &mut Given, root: &str) -> Result<Found> {
    let (mut taken, mut left) = (Vec::new(), Vec::new());
    for (index, item) in given.items.iter().enumerate().filter(|(_, item)| !is_litter(&item.path)) {
        match seen_from(&item.path, root) {
            Some(to) if !is(to, &PROGRAMS) && !is_parked(to) && (to.contains('/') || !is_paper(to)) => {
                taken.push((index, to.to_owned()));
            }
            _ => left.push(item.path.clone()),
        }
    }
    // The one the archive is named after, when several are loaded.
    let bare = |text: &str| text.to_lowercase().replace([' ', '-', '_', '.'], "");
    let archive = bare(stem(&given.name));
    let natives: Vec<&(usize, String)> = taken.iter().filter(|(_, to)| switch::native(to)).collect();
    let main = natives.iter().find(|(_, to)| archive.starts_with(&bare(stem(to)))).or(natives.first());
    let (index, name) = main.map(|(index, to)| (*index, stem(to).to_owned())).ok_or_else(|| nothing_in(given))?;
    let bytes = given.bytes(index, MAX_MEMBER)?;
    let version = numbers_in(&bytes).map(version_text).unwrap_or_default();
    if is(&given.items[index].path, &["asi"]) && bytes.windows(VISE_PLUGIN.len()).any(|text| text == VISE_PLUGIN) {
        taken.iter_mut().for_each(|(_, to)| *to = format!("{}plugins/{to}", switch::VISE));
    }
    Ok(Found { name, version, taken, left, rewritten: HashMap::new() })
}

/// `1.2.0`, or `1.2.0.4` when the fourth number says something; empty when the file says nothing.
fn version_text(numbers: [u32; 4]) -> String {
    match numbers {
        [0, 0, 0, 0] => String::new(),
        [major, minor, patch, 0] => format!("{major}.{minor}.{patch}"),
        [major, minor, patch, build] => format!("{major}.{minor}.{patch}.{build}"),
    }
}

/// The folder of a Lua mod whose files are at the top of the zip: the zip's own name.
fn folder_named_after(zip: &str) -> String {
    let taken = |c: char| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c };
    let name: String = stem(zip).chars().map(taken).take(64).collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    if switch::safe_name(name) { name.to_owned() } else { "lua-mod".to_owned() }
}

fn lua_mod(given: &Given, all: &[LuaMod], root: &str) -> Result<Found> {
    let here: Vec<&LuaMod> = all.iter().filter(|found| parent(&found.folder) == root).collect();
    let [found] = here[..] else {
        return Err(refuse(Why::Several, &given.name));
    };
    let folder =
        if found.folder.is_empty() { folder_named_after(&given.name) } else { last(&found.folder).to_owned() };
    if BUILT_IN_LUA.iter().any(|own| own.eq_ignore_ascii_case(&folder)) {
        return Err(refuse(Why::MandyFile, folder));
    }
    let (mut taken, mut left) = (Vec::new(), Vec::new());
    for (index, item) in given.items.iter().enumerate().filter(|(_, item)| !is_litter(&item.path)) {
        let to = seen_from(&item.path, &found.folder).map(|rest| format!("{folder}/{rest}"));
        match to {
            Some(_) if index == found.index => taken.push((index, format!("{folder}/mod.json"))),
            Some(to) if !is(&to, &PROGRAMS) && !is_parked(&to) => taken.push((index, to)),
            _ => left.push(item.path.clone()),
        }
    }
    let text = |key: &str| found.json.get(key).and_then(Value::as_str).map(str::trim).unwrap_or_default();
    let unreadable = || refuse(Why::LuaManifest, format!("{folder}/mod.json"));
    let script = plain(text("script")).ok().filter(|script| extension(script) == "lua").ok_or_else(unreadable)?;
    let script = format!("{folder}/{script}");
    ensure!(taken.iter().any(|(_, to)| to.eq_ignore_ascii_case(&script)), unreadable());
    // The switch of the page is what turns it on and off: a mod that comes off would do nothing, and not say why.
    let mut rewritten = HashMap::new();
    match found.json.get("enabled") {
        None | Some(Value::Bool(true)) => {}
        Some(Value::Bool(false)) => {
            let mut json = found.json.clone();
            json.insert("enabled".to_owned(), true.into());
            let mut text = serde_json::to_string_pretty(&json)?;
            text.push('\n');
            rewritten.insert(found.index, text.into_bytes());
        }
        Some(_) => return Err(unreadable()),
    }
    let shown = |c: &char| !c.is_control() && !misleads(*c);
    let short = |text: &str, most: usize| text.chars().filter(shown).take(most).collect::<String>();
    let name = short(text("name"), 80);
    let name = if name.trim().is_empty() { folder.clone() } else { name };
    Ok(Found { name, version: short(text("version"), 32), taken, left, rewritten })
}

// -------------------------------------------------------------------------------------- where it goes in the folder

/// The mods folder, each of its folders read once: what is at a place whatever its capitals, as the game finds it.
struct Shelf<'a> {
    dir: &'a Path,
    seen: HashMap<PathBuf, BTreeMap<String, String>>,
}

impl Shelf<'_> {
    fn named(&mut self, folder: &Path, name: &str) -> Option<String> {
        let at = self.dir.join(folder);
        let names = self.seen.entry(folder.to_owned()).or_insert_with(|| {
            let entries = fs::read_dir(at).into_iter().flatten().flatten();
            let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
            names.map(|name| (name.to_lowercase(), name)).collect()
        });
        names.get(&name.to_lowercase()).cloned()
    }

    /// `to` with the capitals of the folders that are there, and the file that is at that place, on or off.
    fn find(&mut self, to: &str) -> Result<(String, Option<PathBuf>)> {
        let mut at = PathBuf::new();
        for part in parent(to).split('/').filter(|part| !part.is_empty()) {
            let own = self.named(&at, part);
            at.push(own.as_deref().unwrap_or(part));
            // A file where the mod has a folder; a link is not followed.
            if own.is_some() && !fs::symlink_metadata(self.dir.join(&at)).is_ok_and(|meta| meta.is_dir()) {
                return Err(refuse(Why::InTheWay, slashed(&at)));
            }
        }
        let suffixes: &[&str] = if switch::loadable(to) { &["", ".disabled", ".off"] } else { &[""] };
        let own = suffixes.iter().find_map(|suffix| self.named(&at, &format!("{}{suffix}", last(to))));
        Ok((slashed(&at.join(last(to))), own.map(|own| self.dir.join(&at).join(own))))
    }
}

struct Step {
    /// The file of what was given.
    index: usize,
    to: String,
    size: u64,
    sha256: String,
    change: Change,
    /// What is at its place now.
    there: Option<PathBuf>,
    /// Its line in the record, when the one that is there stays.
    record: Option<Written>,
}

struct Plan {
    id: String,
    name: String,
    version: String,
    needs: Vec<String>,
    steps: Vec<Step>,
    left: Vec<String>,
    rewritten: HashMap<usize, Vec<u8>>,
    previous: Option<Installed>,
    /// The files of the version that is there that the new one no longer has, still as they were written.
    dropped: Vec<(PathBuf, Written)>,
    /// Those of them that were changed since: they stay.
    stay: Vec<String>,
    /// The mod is off, and stays off.
    off: bool,
    listed: Option<Listed>,
}

impl Plan {
    /// Names all that will be done: the same again only when nothing changed, in what was given or in the mods folder.
    fn digest(&self, dir: &Path) -> String {
        let mut sha = Sha256::new();
        sha.update(format!("{}\n{}\n{}\n", dir.display(), self.id, self.off));
        for step in &self.steps {
            sha.update(format!("{}\n{}\n{:?}\n{:?}\n", step.to, step.sha256, step.change, step.there));
        }
        for (path, _) in &self.dropped {
            sha.update(format!("{}\n", path.display()));
        }
        format!("{:x}", sha.finalize())
    }
}

fn brings(entry: &Mod, file: &str) -> bool {
    known_targets(entry).iter().any(|rel| slashed(rel).eq_ignore_ascii_case(file))
}

/// The mod of the catalogue that puts `file` in the mods folder, when it can be installed.
fn listed(catalogue: &[Mod], file: &str) -> Option<Listed> {
    let mut offered = catalogue.iter().filter(|entry| !entry.withdrawn && !entry.pending());
    offered.find(|entry| brings(entry, file)).map(|entry| Listed { id: entry.id.clone(), name: entry.name.clone() })
}

/// The libraries beside leonida.exe and in its folders (in small letters): the game finds them, and a mod of the same
/// name would be taken for them.
fn libraries_of_mandy(around: &Around) -> BTreeSet<String> {
    let mods = fs::canonicalize(around.dir).ok();
    let mut out = BTreeSet::new();
    let mut read = |folder: &Path| -> Vec<PathBuf> {
        let mut folders = Vec::new();
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().to_lowercase());
            if path.is_dir() {
                folders.push(path);
            } else if extension(&name) == "dll" {
                out.insert(name);
            }
        }
        folders
    };
    for folder in read(around.exe_dir) {
        let is_mods = file_name(&folder).eq_ignore_ascii_case("mods") || (mods.is_some() && fs::canonicalize(&folder).ok() == mods);
        if !is_mods {
            read(&folder);
        }
    }
    out
}

/// The mods of the folder that `imports` name; refused when Windows would not find one of them: the game would leave the
/// mod out without a word.
fn needs_of(imports: &[String], own: &BTreeSet<String>, mandy: &BTreeSet<String>, around: &Around) -> Result<Vec<String>> {
    let there = switch::scan(around.dir).unwrap_or_default();
    let mut needs = Vec::new();
    for import in imports {
        let lower = import.to_lowercase();
        let of_windows = WINDOWS_FILES.contains(&lower.as_str()) || lower.starts_with("api-ms-") || lower.starts_with("ext-ms-");
        if of_windows || own.contains(&lower) || mandy.contains(&lower) {
            continue;
        }
        if let Some(item) = there.iter().find(|item| item.name.to_lowercase() == lower) {
            if !item.enabled {
                return Err(refuse(Why::HostOff, &item.name));
            }
            needs.push(item.name.clone());
            continue;
        }
        // Not a plain name: nothing is looked for by it.
        let plain = switch::safe_name(import);
        let known = if plain { (around.system)(&lower) } else { Some(false) };
        let beside_vise = plain && around.dir.join(switch::VISE).join(import).is_file();
        if known == Some(true) || beside_vise || (plain && around.loaded.iter().any(|folder| folder.join(import).is_file())) {
            continue;
        }
        if plain && switch::parked(around.dir, &format!("{}{import}", switch::VISE)).is_some() {
            return Err(refuse(Why::HostOff, import));
        }
        // Where Windows' own libraries cannot be known, only what is surely a mod's.
        if known == Some(false) || around.catalogue.iter().any(|entry| brings(entry, import)) {
            let offered = listed(around.catalogue, import).or_else(|| listed(around.catalogue, &format!("{}{import}", switch::VISE)));
            return Err(Refusal { why: Why::Host, file: import.clone(), owner: None, listed: offered }.into());
        }
    }
    Ok(needs)
}

/// Each place once, whatever its capitals, and no file where another needs a folder. Gives them in small letters.
fn places_of(taken: &[(usize, String)]) -> Result<BTreeSet<String>> {
    let (mut places, mut folders) = (BTreeSet::new(), BTreeSet::new());
    for (_, to) in taken {
        let lower = to.to_lowercase();
        if lower == MANIFEST || lower == super::order::FILE {
            return Err(refuse(Why::MandyFile, to));
        }
        let mut above = parent(&lower);
        while !above.is_empty() {
            folders.insert(above.to_owned());
            above = parent(above);
        }
        if !places.insert(lower) {
            return Err(refuse(Why::Twice, to));
        }
    }
    match places.intersection(&folders).next() {
        Some(both) => Err(refuse(Why::Twice, both)),
        None => Ok(places),
    }
}

/// What the game would load can be loaded, under a name of its own, and with all it runs on: gives the mods it needs.
fn check_libraries(given: &mut Given, taken: &[(usize, String)], places: &BTreeSet<String>, around: &Around) -> Result<Vec<String>> {
    let mandy = libraries_of_mandy(around);
    let own: BTreeSet<String> = places.iter().map(|place| last(place).to_owned()).collect();
    let mut needs = Vec::new();
    for (index, to) in taken.iter().filter(|(_, to)| switch::native(to) || switch::of_vise(to) && !is(to, &["luau"])) {
        let lower = to.to_lowercase();
        if mandy.contains(&lower) {
            return Err(refuse(Why::MandyFile, to));
        }
        if WINDOWS_FILES.contains(&lower.as_str()) {
            return Err(refuse(Why::WindowsFile, to));
        }
        let image = pe::read(&given.bytes(*index, MAX_MEMBER)?).ok_or_else(|| refuse(Why::NotLoadable, to))?;
        if !image.library {
            return Err(refuse(Why::Program, to));
        }
        if image.machine != pe::X64 || image.managed {
            return Err(refuse(Why::NotLoadable, to));
        }
        for need in needs_of(&image.imports, &own, &mandy, around)? {
            if !needs.contains(&need) {
                needs.push(need);
            }
        }
    }
    let on_vise = places.iter().any(|place| place.starts_with(switch::VISE)) && !places.contains(switch::VISE_CORE);
    if on_vise && !around.dir.join(switch::VISE_CORE).is_file() {
        let file = last(switch::VISE_CORE).to_owned();
        if switch::parked(around.dir, switch::VISE_CORE).is_some() {
            return Err(refuse(Why::HostOff, file));
        }
        return Err(Refusal { why: Why::Host, file, owner: None, listed: listed(around.catalogue, switch::VISE_CORE) }.into());
    }
    if on_vise {
        needs.push(switch::VISE_CORE.to_owned());
    }
    Ok(needs)
}

fn plan(given: &mut Given, around: &Around) -> Result<Plan> {
    let found = find(given, around)?;
    if found.taken.len() > MOST_FILES {
        return Err(refuse(Why::TooBig, &given.name));
    }
    let places = places_of(&found.taken)?;
    // Before any of it is held whole in memory: this is where a zip that would fill it is stopped.
    let mut total = 0_u64;
    let mut digests = Vec::new();
    for (index, _) in &found.taken {
        let (sha256, size) = match found.rewritten.get(index) {
            Some(bytes) => (format!("{:x}", Sha256::digest(bytes)), bytes.len() as u64),
            None => given.digest(*index)?,
        };
        total = total.saturating_add(size);
        given.check_total(total)?;
        digests.push((sha256, size));
    }
    let needs = check_libraries(given, &found.taken, &places, around)?;

    let manifest = load_manifest(around.dir)?;
    let mut owners: HashMap<String, (&String, &Written)> = HashMap::new();
    for (id, installed) in &manifest.mods {
        owners.extend(installed.files.iter().map(|file| (file.path.to_lowercase(), (id, file))));
    }
    let loaded: Vec<&String> = found.taken.iter().map(|(_, to)| to).filter(|to| switch::loadable(to)).collect();
    // The same mod is one that was imported, and that the game loads by one of the same files.
    let previous = loaded.iter().find_map(|to| {
        let (id, _) = owners.get(&to.to_lowercase())?;
        manifest.mods.get_key_value(*id).filter(|(_, installed)| installed.imported.is_some())
    });
    // The names a mod gives its own settings and folder: its file's, or its Lua folder's.
    let heads: BTreeSet<String> = loaded
        .iter()
        .map(|to| match to.split_once('/') {
            Some((folder, _)) if !switch::of_vise(to) => folder.to_lowercase(),
            _ => stem(to).to_lowercase(),
        })
        .collect();
    // (Of VISE's folder, what is in one of the mod's name there, or has its name.)
    let is_its_own = |to: &str| match to.strip_prefix(switch::VISE).and_then(|of_vise| of_vise.split_once('/')).map_or(to, |(_, rest)| rest).split_once('/') {
        Some((folder, _)) => heads.contains(&folder.to_lowercase()),
        None => heads.contains(&stem(to).to_lowercase()) || to.eq_ignore_ascii_case("vise/vise.ini"),
    };

    let mut shelf = Shelf { dir: around.dir, seen: HashMap::new() };
    let mut steps = Vec::new();
    for ((index, to), (sha256, size)) in found.taken.iter().zip(digests) {
        let (to, there) = shelf.find(to)?;
        let owner = owners.get(&to.to_lowercase());
        let mine = owner.filter(|(id, _)| previous.is_some_and(|(own, _)| own == *id));
        if let (Some((id, _)), None) = (owner, mine) {
            let owner = Some(title(id, &manifest, around.catalogue));
            return Err(Refusal { why: Why::OtherMod, file: to, owner, listed: None }.into());
        }
        let mut record = None;
        let change = match (&there, mine) {
            (None, _) => Change::New,
            (Some(path), _) if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) => {
                return Err(refuse(Why::InTheWay, to));
            }
            (Some(path), Some((_, written))) => {
                if is_code(&to) || is_as_written(path, written) {
                    Change::Replaced
                } else {
                    record = Some((*written).clone());
                    Change::Kept
                }
            }
            // Settings left by an earlier removal, or made by the mod itself: they are the player's.
            (Some(_), None) if !is_code(&to) && is_its_own(&to) => Change::Kept,
            (Some(_), None) => return Err(refuse(if switch::loadable(&to) { Why::ByHand } else { Why::InTheWay }, to)),
        };
        steps.push(Step { index: *index, to, size, sha256, change, there, record });
    }

    let (mut dropped, mut stay) = (Vec::new(), Vec::new());
    let gone = |file: &&Written| !places.contains(&file.path.to_lowercase());
    for file in previous.iter().flat_map(|(_, installed)| &installed.files).filter(gone) {
        let path = place(around.dir, &safe_relative(&file.path)?);
        if fs::symlink_metadata(&path).is_err() {
            continue;
        }
        if is_as_written(&path, file) { dropped.push((path, file.clone())) } else { stay.push(file.path.clone()) }
    }
    Ok(Plan {
        id: previous.map_or_else(|| new_id(&found.name, &manifest), |(id, _)| id.clone()),
        off: previous.is_some_and(|(_, installed)| is_off(around.dir, installed)),
        listed: loaded.iter().find_map(|to| listed(around.catalogue, to)),
        previous: previous.map(|(_, installed)| installed.clone()),
        name: found.name,
        version: found.version,
        needs,
        steps,
        left: found.left,
        rewritten: found.rewritten,
        dropped,
        stay,
    })
}

pub(super) fn is_as_written(path: &Path, written: &Written) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
        && file_hash(path).is_some_and(|sha| sha.eq_ignore_ascii_case(&written.sha256))
}

/// The name the page gives the mod `id` of the record.
fn title(id: &str, manifest: &Manifest, catalogue: &[Mod]) -> String {
    let imported = manifest.mods.get(id).and_then(|installed| installed.imported.as_ref()).map(|origin| &origin.name);
    let offered = || catalogue.iter().find(|entry| entry.id == id).map(|entry| &entry.name);
    imported.or_else(offered).cloned().unwrap_or_else(|| id.to_owned())
}

fn new_id(name: &str, manifest: &Manifest) -> String {
    let words: String =
        name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(48).collect();
    let base = format!("{PREFIX}{}", words.trim_matches('-'));
    let mut id = base.clone();
    let mut again = 2;
    while manifest.mods.contains_key(&id) {
        id = format!("{base}-{again}");
        again += 1;
    }
    id
}

/// Whether one of the files the game loads the mod by is there and off.
pub(super) fn is_off(dir: &Path, installed: &Installed) -> bool {
    let mut loaded = installed.files.iter().filter(|file| switch::loadable(&file.path));
    loaded.any(|file| !dir.join(&file.path).exists() && switch::parked(dir, &file.path).is_some())
}

// ---------------------------------------------------------------------------------------------- the look and the yes

/// What was looked at last: the paths that were given, the digest of what would be done with them, the mod's name, and its id when a version of it is there.
type LookedAt = Option<(Vec<PathBuf>, String, String, Option<String>)>;
static LOOKED_AT: Mutex<LookedAt> = Mutex::new(None);

fn looked_at() -> MutexGuard<'static, LookedAt> {
    LOOKED_AT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks at what the player gave. Only reads: neither the mods folder nor anything else is written.
pub fn look(paths: &[PathBuf], around: &Around) -> Result<Answer> {
    *looked_at() = None;
    match see(paths, around) {
        Ok(look) => {
            let id = look.replaces.as_ref().map(|earlier| earlier.id.clone());
            *looked_at() = Some((paths.to_vec(), look.digest.clone(), look.name.clone(), id));
            Ok(Answer::Ready { look })
        }
        Err(error) => error.downcast::<Refusal>().map(|refusal| Answer::Refused { refusal }),
    }
}

fn see(paths: &[PathBuf], around: &Around) -> Result<Look> {
    let mut given = Given::open(paths, around.dir)?;
    let mut plan = plan(&mut given, around)?;
    let digest = plan.digest(around.dir);
    // What the game loads first: it is what the others are for.
    plan.steps.sort_by_key(|step| (!switch::loadable(&step.to), step.to.to_lowercase()));
    Ok(Look {
        digest,
        name: plan.name,
        version: plan.version,
        from: given.name,
        folder: around.dir.to_owned(),
        files: plan.steps.into_iter().map(|step| Shown { to: step.to, size: step.size, change: step.change }).collect(),
        left: plan.left,
        removed: plan.dropped.into_iter().map(|(_, file)| file.path).collect(),
        stays: plan.stay,
        replaces: plan.previous.map(|installed| Earlier {
            id: plan.id,
            name: installed.imported.map(|origin| origin.name).unwrap_or_default(),
            version: installed.version,
        }),
        listed: plan.listed,
    })
}

const CHANGED: &str = "[mod-changed] This is no longer what was looked at: give it again";

/// Puts in the mods folder what [`look`] showed under `digest`, all of it or nothing. Gives the files of an earlier
/// version that stay because they were changed.
pub fn import(digest: &str, around: &Around) -> Result<Vec<String>> {
    let seen = looked_at().take();
    let (paths, ..) = seen.filter(|(_, seen, ..)| seen == digest).context(CHANGED)?;
    put(&paths, digest, around, &mut |_| Ok(()))
}

/// The name of the mod looked at last, and its id in the record when a version of it is there, which the import would replace.
pub fn looked_at_last() -> (String, Option<String>) {
    looked_at().as_ref().map(|(_, _, name, id)| (name.clone(), id.clone())).unwrap_or_default()
}

fn put(paths: &[PathBuf], digest: &str, around: &Around, before: &mut dyn FnMut(&Path) -> Result<()>) -> Result<Vec<String>> {
    let mut given = Given::open(paths, around.dir).context(CHANGED)?;
    let mut plan = plan(&mut given, around).context(CHANGED)?;
    ensure!(plan.digest(around.dir) == digest, CHANGED);
    let stay = std::mem::take(&mut plan.stay);
    write(&mut given, plan, around.dir, before)?;
    Ok(stay)
}

/// A file of the mod, written beside its place and not in it yet.
pub(super) struct Staged {
    pub file: NamedTempFile,
    pub target: PathBuf,
    pub loadable: bool,
}

enum Done {
    Placed(PathBuf),
    /// Moved from its place, to there.
    Aside(PathBuf, PathBuf),
}

/// Carries `plan` out. `before` is called with each file about to be touched: an error it gives is a step that fails.
fn write(given: &mut Given, plan: Plan, dir: &Path, before: &mut dyn FnMut(&Path) -> Result<()>) -> Result<()> {
    let made_dir = !dir.exists();
    fs::create_dir_all(dir).with_context(|| format!("Creating {}", dir.display()))?;
    let old = load_manifest(dir)?;
    let clean = |made: &[PathBuf]| {
        remove_empty(dir, made);
        if made_dir {
            let _ = fs::remove_dir(dir);
        }
    };
    let mut made: Vec<PathBuf> = Vec::new();
    let staged = match stage_all(given, &plan, dir, &mut made, before) {
        Ok(staged) => staged,
        Err(error) => {
            clean(&made);
            return Err(error);
        }
    };

    let mut dirs = plan.previous.map(|installed| installed.dirs).unwrap_or_default();
    for folder in made.iter().map(|rel| slashed(rel)) {
        if !dirs.contains(&folder) {
            dirs.push(folder);
        }
    }
    let files = plan.steps.iter().filter_map(|step| match step.change {
        Change::Kept => step.record.clone(),
        _ => Some(Written { path: step.to.clone(), sha256: step.sha256.clone(), setting: !is_code(&step.to) }),
    });
    let files = files.collect();
    let folders: Vec<PathBuf> = dirs.iter().map(PathBuf::from).collect();
    let imported = Some(Origin { name: plan.name, from: given.name.clone(), needs: plan.needs });
    let mut new = old.clone();
    new.schema = 1;
    new.mods.insert(plan.id.clone(), Installed { version: plan.version, files, dirs, at: seconds_now(), imported });
    // Until the files of the earlier version that leave are gone, they are the mod's too.
    let mut meanwhile = new.clone();
    if let Some(installed) = meanwhile.mods.get_mut(&plan.id) {
        installed.files.extend(plan.dropped.iter().map(|(_, file)| file.clone()));
    }
    if let Err(error) = save_manifest(dir, &meanwhile) {
        drop(staged);
        clean(&made);
        return Err(error);
    }

    let replaced = plan.steps.into_iter().filter(|step| step.change == Change::Replaced).filter_map(|step| step.there);
    let leaving: Vec<PathBuf> = replaced.chain(plan.dropped.into_iter().map(|(path, _)| path)).collect();
    let Err(error) = exchange(dir, leaving, staged, before, || save_manifest(dir, &new)) else {
        // Those of the earlier version that have nothing in them any more.
        remove_empty(dir, &folders);
        return Ok(());
    };
    // With a file that would not go back, the record of the change stays: every file of the mod is still known, and it can be
    // removed or imported again.
    if !error.is::<switch::RollbackFailed>() {
        save_manifest(dir, &old)?;
        clean(&made);
    }
    Err(error)
}

/// Takes the files `leaving` out of the mods folder `dir` and puts `staged` in, then `save`. When a step fails, what was moved goes back; the error is a
/// [`switch::RollbackFailed`] when that fails too.
pub(super) fn exchange(
    dir: &Path,
    mut leaving: Vec<PathBuf>,
    mut staged: Vec<Staged>,
    before: &mut dyn FnMut(&Path) -> Result<()>,
    save: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // What the game loads leaves first and comes last: stopped in between, no mod is there with half its files.
    let is_loaded = |path: &PathBuf| {
        let name = slashed(path.strip_prefix(dir).unwrap_or(path));
        switch::loadable(&name) || is_parked(&name)
    };
    leaving.sort_by_key(|path| !is_loaded(path));
    staged.sort_by_key(|one| one.loadable);
    let mut done = Vec::new();
    let Err(error) = move_all(leaving, staged, &mut done, before).and_then(|()| save()) else {
        for step in done {
            if let Done::Aside(_, aside) = step {
                let _ = fs::remove_file(aside);
            }
        }
        return Ok(());
    };
    let mut failures = Vec::new();
    for step in done.into_iter().rev() {
        let (path, back) = match &step {
            Done::Placed(path) => (path, fs::remove_file(path)),
            Done::Aside(path, aside) => (path, switch::rename_new(aside, path)),
        };
        if let Err(why) = back {
            failures.push(format!("{}: {why}", path.display()));
        }
    }
    if failures.is_empty() { Err(error) } else { Err(error.context(switch::RollbackFailed(failures.join("; ")))) }
}

fn stage_all(
    given: &mut Given,
    plan: &Plan,
    dir: &Path,
    made: &mut Vec<PathBuf>,
    before: &mut dyn FnMut(&Path) -> Result<()>,
) -> Result<Vec<Staged>> {
    let root = fs::canonicalize(dir)?;
    let mut staged = Vec::new();
    for step in plan.steps.iter().filter(|step| step.change != Change::Kept) {
        let rel = safe_relative(&step.to)?;
        let loadable = switch::loadable(&step.to);
        let target = if plan.off && loadable { dir.join(format!("{}.disabled", step.to)) } else { dir.join(&rel) };
        before(&target)?;
        for missing in missing_dirs(dir, &rel) {
            fs::create_dir(dir.join(&missing)).with_context(|| format!("Creating {}", missing.display()))?;
            made.push(missing);
        }
        let folder = target.parent().context("A file of the mod has no folder")?;
        ensure!(within(&fs::canonicalize(folder)?, &root), "{} leads out of the mods folder", step.to);
        let (file, sha256) = match plan.rewritten.get(&step.index) {
            Some(bytes) => stage(bytes.as_slice(), folder, &step.to)?,
            None => stage(given.reader(step.index)?, folder, &step.to)?,
        };
        ensure!(sha256 == step.sha256, CHANGED);
        staged.push(Staged { file, target, loadable });
    }
    Ok(staged)
}

fn move_all(
    leaving: Vec<PathBuf>,
    staged: Vec<Staged>,
    done: &mut Vec<Done>,
    before: &mut dyn FnMut(&Path) -> Result<()>,
) -> Result<()> {
    for (index, path) in leaving.into_iter().enumerate() {
        before(&path)?;
        let aside = path.with_file_name(format!("{}.{}-{index}.old", file_name(&path), std::process::id()));
        switch::rename_new(&path, &aside).with_context(|| format!("Replacing {}", path.display()))?;
        done.push(Done::Aside(path, aside));
    }
    for one in staged {
        before(&one.target)?;
        let placed = one.file.persist_noclobber(&one.target);
        placed.map_err(|failed| failed.error).with_context(|| format!("Writing {}", one.target.display()))?;
        done.push(Done::Placed(one.target));
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------- once it is there

/// What the game loads of the mods in folders the launcher brought: the `mod.json` of imported Lua mods, and VISE with its plugins and scripts.
pub fn in_folders(dir: &Path) -> Vec<String> {
    let manifest = load_manifest(dir).unwrap_or_default();
    let of = |installed: Installed| {
        let imported = installed.imported.is_some();
        installed.files.into_iter().map(|file| file.path).filter(move |path| switch::of_vise(path) || imported && switch::lua(path))
    };
    manifest.mods.into_values().flat_map(of).collect()
}

/// The files of the record that are imported mods', in small letters.
pub(super) fn owned(manifest: &Manifest) -> BTreeSet<String> {
    let imported = manifest.mods.values().filter(|installed| installed.imported.is_some());
    imported.flat_map(|installed| &installed.files).map(|file| file.path.to_lowercase()).collect()
}

/// The imported mods of the record, and how they are in the folder.
pub(super) fn statuses(dir: &Path, manifest: &Manifest) -> Vec<Status> {
    let status = |(id, installed): (&String, &Installed)| {
        let origin = installed.imported.as_ref()?;
        let (mut size, mut changed) = (0, Vec::new());
        for file in &installed.files {
            let path = place(dir, Path::new(&file.path));
            let there = fs::metadata(&path).ok();
            size += there.as_ref().map_or(0, fs::Metadata::len);
            // Settings are the player's to change, and data the mod's own.
            let as_it_was = if is_code(&file.path) { is_as_written(&path, file) } else { there.is_some() || is(&file.path, &SETTINGS) };
            if !as_it_was {
                changed.push(file.path.clone());
            }
        }
        let is_loaded = |name: &&String| switch::loadable(name) && place(dir, Path::new(name)).is_file();
        Some(Status {
            id: id.clone(),
            name: origin.name.clone(),
            version: installed.version.clone(),
            from: origin.from.clone(),
            size,
            files: installed.files.iter().map(|file| &file.path).filter(is_loaded).cloned().collect(),
            off: is_off(dir, installed),
            changed,
            needs: origin.needs.clone(),
            missing_needs: origin.needs.iter().filter(|need| !is_there(dir, Path::new(need))).cloned().collect(),
            parts: installed.files.iter().map(|file| file.path.clone()).collect(),
        })
    };
    let mut out: Vec<Status> = manifest.mods.iter().filter_map(status).collect();
    out.sort_by_key(|status| status.name.to_lowercase());
    out
}

/// Hands the mod `names` (its `.dll` or `.asi` files), which the player put there by hand, to the launcher: it can then
/// be removed, and replaced by a newer one. Only those files are its own from then on: what lies beside them may be the
/// player's settings or another mod's, nobody can tell, so it is left out of the record and never deleted.
pub fn adopt(names: &[String], dir: &Path) -> Result<()> {
    const GONE: &str = "Mod no longer listed. Refresh and try again.";
    let mut manifest = load_manifest(dir)?;
    let there = switch::scan(dir)?;
    let (mut files, mut version) = (Vec::new(), String::new());
    for name in names {
        let item = there.iter().find(|item| item.name.eq_ignore_ascii_case(name)).context(GONE)?;
        ensure!(!item.conflict, "{name} is there twice, on and off: delete one of the two");
        let mut known = manifest.mods.values().flat_map(|installed| &installed.files);
        ensure!(!known.any(|file| file.path.eq_ignore_ascii_case(name)), "The launcher knows {name} already");
        ensure!(item.size <= MAX_MEMBER, "{name} exceeds the file size limit");
        let bytes = fs::read(&item.path).with_context(|| format!("Reading {}", item.path.display()))?;
        if version.is_empty() {
            version = numbers_in(&bytes).map(version_text).unwrap_or_default();
        }
        files.push(Written { path: item.name.clone(), sha256: format!("{:x}", Sha256::digest(&bytes)), setting: false });
    }
    let name = stem(&files.first().context(GONE)?.path).to_owned();
    let id = new_id(&name, &manifest);
    let imported = Some(Origin { name, ..Origin::default() });
    manifest.schema = 1;
    manifest.mods.insert(id, Installed { version, files, dirs: Vec::new(), at: seconds_now(), imported });
    save_manifest(dir, &manifest)
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
