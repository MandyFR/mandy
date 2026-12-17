//! The Mods page: third-party mods from the launcher's own catalogue (`catalogue/mods.json`, compiled in), installed
//! into the mods folder leonida.exe loads its native mods from (`apps/leonida/src/mods.rs`: every `.dll` / `.asi` of
//! `<exe-dir>\mods` and of the folder above's `mods`, the `.asi` files beside `ViceHook.dll` left to ViceHook).
//!
//! - Each mod is one or more release files of its official repository, pinned by size and SHA-256. A file whose hash
//!   the catalogue does not have yet ("pending") is never downloaded: the mod shows as coming soon.
//! - A download goes to a temporary file outside the mods folder and is checked (size, then SHA-256) before anything is
//!   written there. Only then are the mod's files staged beside their place and moved in, all paths checked to stay
//!   inside the mods folder (no `..`, no absolute path, no link leading out).
//! - A file already in the mods folder that the launcher did not write for this mod is never replaced: the install
//!   stops before writing anything.
//! - What the launcher wrote is listed, with each file's SHA-256 and the folders it made, in the manifest
//!   ([`MANIFEST`]) in the mods folder. Remove deletes only those files, and only while they still have the bytes the
//!   launcher wrote (a file the player or the mod changed stays), then the folders it made once they are empty.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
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
    Picture,
    Scripts,
    Multiplayer,
    World,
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
    pub description: Texts,
    /// No longer offered: shown only where its files are in the mods folder, to be removed, and never installed.
    #[serde(default)]
    pub withdrawn: bool,
    /// Files the mod needs in the mods folder that another mod brings (ViceHook.dll).
    #[serde(default)]
    pub needs: Vec<String>,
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
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Written {
    path: String,
    sha256: String,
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
    pub description: Texts,
    pub needs: Vec<String>,
    /// What `needs` names that is not in the mods folder.
    pub missing_needs: Vec<String>,
    /// The download, in bytes.
    pub size: u64,
    /// No checked SHA-256 yet: coming soon, nothing is downloaded.
    pub pending: bool,
    /// No longer offered (`Mod::withdrawn`): it can only be removed.
    pub withdrawn: bool,
    pub state: State,
    pub installed_version: Option<String>,
    /// The files of a `Changed` install that are missing or no longer as written.
    pub changed: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub folder: PathBuf,
    pub mods: Vec<Status>,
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
    let (state, installed_version, changed) = match manifest.mods.get(&entry.id) {
        Some(installed) => {
            let changed: Vec<String> = installed
                .files
                .iter()
                .filter(|file| {
                    safe_relative(&file.path)
                        .ok()
                        .and_then(|rel| file_hash(&dir.join(rel)))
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
        None if known_targets(entry).iter().any(|rel| dir.join(rel).exists()) => (State::ByHand, None, Vec::new()),
        None => (State::NotInstalled, None, Vec::new()),
    };
    Status {
        id: entry.id.clone(),
        name: entry.name.clone(),
        author: entry.author.clone(),
        kind: entry.kind,
        version: entry.version.clone(),
        repo: entry.repo.clone(),
        description: entry.description.clone(),
        needs: entry.needs.clone(),
        missing_needs: entry
            .needs
            .iter()
            .filter(|need| safe_relative(need).map_or(true, |rel| !dir.join(rel).is_file()))
            .cloned()
            .collect(),
        size: entry.assets.iter().map(|asset| asset.size).sum(),
        pending: entry.pending(),
        withdrawn: entry.withdrawn,
        state,
        installed_version,
        changed,
    }
}

fn report_for(entries: &[Mod], dir: &Path) -> Result<Report> {
    let manifest = load_manifest(dir)?;
    Ok(Report {
        folder: dir.to_owned(),
        mods: entries
            .iter()
            .map(|entry| status_of(entry, dir, &manifest))
            .filter(|status| !status.withdrawn || status.state != State::NotInstalled)
            .collect(),
    })
}

/// The catalogue's mods and their state in `dir` (a withdrawn one only where its files are there).
pub fn report(dir: &Path) -> Result<Report> {
    report_for(catalogue()?, dir)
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

/// Where a part of a verified download goes.
enum Source {
    /// The whole downloaded file (asset index).
    Whole(usize),
    /// A member of the downloaded archive (asset index, member index).
    Member(usize, usize),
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

/// Installs (or updates, or repairs) `entry` into `dir`, its files fetched by `fetch` (one temporary file per asset,
/// outside `dir`). Refused when a file of the mod has no checked SHA-256, before anything is fetched. Gives the files
/// of an earlier install it kept (changed since it was written) instead of deleting them.
pub fn install(entry: &Mod, dir: &Path, fetch: &mut dyn FnMut(&Asset) -> Result<File>) -> Result<Vec<String>> {
    ensure!(!entry.withdrawn, "{} is no longer offered by the launcher", entry.name);
    ensure!(
        !entry.pending(),
        "{} has no checked SHA-256 yet: the launcher does not download it (coming soon)",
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

    // 2. Where each file goes.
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
    let mut seen = BTreeSet::new();
    let mut planned = Vec::new();
    for (source, to) in plan {
        let rel = safe_relative(&to)?;
        let key = slashed(&rel).to_lowercase();
        ensure!(key != MANIFEST.to_lowercase(), "{} would replace the launcher's record: nothing was written", entry.name);
        ensure!(seen.insert(key), "{} puts two files at {to}: nothing was written", entry.name);
        planned.push((source, rel));
    }

    // 3. Nothing the launcher did not write for this mod is replaced.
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
    for (_, rel) in &planned {
        let key = slashed(rel).to_lowercase();
        ensure!(
            !others.contains(&key),
            "{} is another mod's file: nothing was written. Remove that mod first.",
            slashed(rel)
        );
        let target = dir.join(rel);
        if fs::symlink_metadata(&target).is_ok() {
            ensure!(
                own.contains(&key) && target.is_file(),
                "{} is already in the mods folder and the launcher did not put it there for {}: nothing was written",
                slashed(rel),
                entry.name
            );
        }
    }

    // 4. Staged beside their place, inside the mods folder, then moved in.
    fs::create_dir_all(dir).with_context(|| format!("Creating {}", dir.display()))?;
    let root = fs::canonicalize(dir)?;
    let mut made: Vec<PathBuf> = Vec::new();
    let staged = (|| -> Result<Vec<(PathBuf, NamedTempFile, String)>> {
        let mut staged = Vec::new();
        for (source, rel) in &planned {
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
            };
            staged.push((rel.clone(), file, sha));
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

    // 5. An update's files that the new version no longer has go, if unchanged.
    let new_paths: BTreeSet<String> = staged.iter().map(|(rel, _, _)| slashed(rel).to_lowercase()).collect();
    let mut kept = Vec::new();
    if let Some(previous) = &previous {
        for file in previous.files.iter().filter(|file| !new_paths.contains(&file.path.to_lowercase())) {
            kept.extend(delete_if_unchanged(dir, file)?);
        }
    }

    let mut written = Vec::new();
    for (rel, file, sha) in staged {
        let target = dir.join(&rel);
        file.persist(&target).with_context(|| format!("Installing {}", target.display()))?;
        written.push(Written { path: slashed(&rel), sha256: sha });
    }
    let mut dirs: Vec<String> = previous.map(|installed| installed.dirs).unwrap_or_default();
    for folder in made.iter().map(|rel| slashed(rel)) {
        if !dirs.contains(&folder) {
            dirs.push(folder);
        }
    }
    manifest.schema = 1;
    manifest.mods.insert(entry.id.clone(), Installed { version: entry.version.clone(), files: written, dirs });
    save_manifest(dir, &manifest)?;
    Ok(kept)
}

/// Deletes a file the launcher wrote while it still has those bytes; gives its path when it was kept.
fn delete_if_unchanged(dir: &Path, file: &Written) -> Result<Option<String>> {
    let target = dir.join(safe_relative(&file.path)?);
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

    fn entry(id: &str, assets: Vec<Asset>) -> Mod {
        Mod {
            id: id.to_owned(),
            name: id.to_owned(),
            author: "someone".to_owned(),
            kind: Kind::Menu,
            version: "v1".to_owned(),
            repo: "https://github.com/someone/sample".to_owned(),
            description: texts(),
            withdrawn: false,
            needs: Vec::new(),
            assets,
        }
    }

    fn file_asset(name: &str, body: &[u8], to: &str) -> Asset {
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
    struct Served {
        files: BTreeMap<String, Vec<u8>>,
        calls: usize,
    }

    impl Served {
        fn new(files: &[(&str, &[u8])]) -> Self {
            Self { files: files.iter().map(|(name, body)| ((*name).to_owned(), body.to_vec())).collect(), calls: 0 }
        }

        fn fetch(&mut self) -> impl FnMut(&Asset) -> Result<File> + '_ {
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

    fn listing(dir: &Path) -> Vec<String> {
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
            assert!(
                entry.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "{}",
                entry.id
            );
            assert!(entry.repo.starts_with("https://github.com/") && !entry.repo.ends_with('/'), "{}", entry.repo);
            let d = &entry.description;
            for (lang, text) in
                [("en", &d.en), ("fr", &d.fr), ("de", &d.de), ("es", &d.es), ("pt", &d.pt), ("ru", &d.ru)]
            {
                assert!(text.trim().len() > 20, "{} has no {lang} description", entry.id);
            }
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
        }
    }

    /// No other port of the game is named anywhere in the catalogue, URLs included: a mod whose name, repository or
    /// release file carries one is left out.
    #[test]
    fn the_catalogue_names_no_other_port() {
        let names = [concat!("la", "rp"), concat!("dar", "ner"), concat!("vic", "tory")];
        for entry in catalogue().unwrap() {
            let d = &entry.description;
            let mut texts = vec![&entry.id, &entry.name, &entry.author, &entry.version, &entry.repo];
            texts.extend([&d.en, &d.fr, &d.de, &d.es, &d.pt, &d.ru]);
            texts.extend(entry.needs.iter());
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
        assert!(error.to_string().contains("coming soon"), "{error}");
        assert_eq!(served.calls, 0);
        assert!(!temp.path().join("mods").exists());
        let status = report_for(&[pending], &temp.path().join("mods")).unwrap();
        assert!(status.mods[0].pending);
        assert_eq!(status.mods[0].state, State::NotInstalled);
    }

    /// Every release file of the shipped catalogue was checked by the maintainers: its size and full SHA-256 are
    /// pinned, so no mod shows as coming soon.
    #[test]
    fn every_shipped_file_has_its_size_and_sha256_pinned() {
        for entry in catalogue().unwrap() {
            assert!(!entry.pending(), "{} is still pending", entry.id);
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
        assert_eq!(installed.files, [Written { path: "sample/core.dll".to_owned(), sha256: sha(b"core") }]);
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

    #[test]
    fn needs_name_the_files_missing_from_the_mods_folder() {
        let temp = tempfile::tempdir().unwrap();
        let mut plugin = entry("plugin", vec![file_asset("p.asi", b"p", "p.asi")]);
        plugin.needs = vec!["ViceHook.dll".to_owned()];
        assert_eq!(report_for(&[plugin.clone()], temp.path()).unwrap().mods[0].missing_needs, ["ViceHook.dll"]);
        fs::write(temp.path().join("ViceHook.dll"), b"hook").unwrap();
        assert!(report_for(&[plugin], temp.path()).unwrap().mods[0].missing_needs.is_empty());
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
