//! What was last done in the mods folder, so that it can be taken back, and the version a mod had before its update, so that the player can go back to it.
//!
//! - All of it is in a folder of the launcher's own ([`FOLDER`]), never in the mods folder: neither engine looks there.
//! - Before a change, the files it may touch are copied there under their SHA-256 ([`change`]). A change that only turns mods on or off copies nothing.
//! - It is taken back only while everything is as it left it: a mod's code that is another one by now stops it before anything moves, and the player's settings
//!   and what the mod wrote since stay ([`undo`]). What comes back is hashed on the way.
//! - It has a limit, [`MOST_BYTES`] and [`MOST_CHANGES`]: the oldest changes go first, then the oldest versions. The player can empty it.
//! - Without room for the copy, or with a record nobody can read, the change is made all the same and cannot be taken back: the page then offers nothing.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, File},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use super::{
    Installed, MAX_MEMBER, Written, file_hash,
    import::{self, Staged},
    is_sha256, load_manifest, missing_dirs, place, remove_empty, safe_relative, save_manifest, slashed, stage, switch, within,
};

/// In the launcher's folder.
const FOLDER: &str = "mods-kept";
const INDEX: &str = "history.json";
/// The most it takes on the disk.
pub const MOST_BYTES: u64 = 512 * 1024 * 1024;
/// The most changes that can be taken back, one after the other.
const MOST_CHANGES: usize = 10;
/// The largest list read.
const MOST_INDEX: u64 = 32 * 1024 * 1024;

const SINCE: &str = "[mod-since] The mods folder is no longer as that change left it: nothing was changed";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum What {
    Install,
    Update,
    Remove,
    On,
    Off,
    Import,
    /// Handed over to the launcher.
    Adopt,
    /// Went back to the version before.
    Back,
    /// The mod's own settings.
    Settings,
    /// The mods of the last game that ended well are on again.
    Good,
}

/// A file a change touched: its SHA-256 before and after, none where it was not there.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Touched {
    path: String,
    before: Option<String>,
    after: Option<String>,
}

/// The line of a mod in the launcher's record, before and after.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Line {
    before: Option<Installed>,
    after: Option<Installed>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Change {
    what: What,
    name: String,
    /// The mods folder it was made in.
    dir: PathBuf,
    files: Vec<Touched>,
    records: BTreeMap<String, Line>,
    /// The bytes from before are kept; else files only changed their names.
    bytes: bool,
}

/// The version of a mod that an update replaced.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Version {
    dir: PathBuf,
    id: String,
    name: String,
    record: Installed,
    /// The bytes of its files, by their place in the record.
    files: BTreeMap<String, String>,
    /// When it was replaced, in seconds since 1970.
    at: u64,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Kept {
    #[serde(default)]
    changes: Vec<Change>,
    #[serde(default)]
    versions: Vec<Version>,
}

/// What the page shows of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// The change "Undo" takes back.
    pub undo: Option<Last>,
    pub versions: Vec<Older>,
    /// What it takes on the disk, and the most it may.
    pub bytes: u64,
    pub most: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Last {
    pub what: What,
    /// The mod's.
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Older {
    pub id: String,
    pub name: String,
    /// Empty when the mod does not say it.
    pub version: String,
    pub at: u64,
}

// ---------------------------------------------------------------------------------------------------- what is kept

fn store(base: &Path) -> PathBuf {
    base.join(FOLDER)
}

fn load(base: &Path) -> Result<Kept> {
    let path = store(base).join(INDEX);
    match fs::metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Kept::default()),
        Err(error) => return Err(error).with_context(|| format!("Reading {}", path.display())),
        Ok(meta) => ensure!(meta.len() <= MOST_INDEX, "{} is too large", path.display()),
    }
    let kept: Kept = serde_json::from_slice(&fs::read(&path)?).with_context(|| format!("Reading {}", path.display()))?;
    let hashes = kept.changes.iter().flat_map(|change| &change.files).flat_map(|file| file.before.iter().chain(&file.after));
    ensure!(hashes.chain(kept.versions.iter().flat_map(|one| one.files.values())).all(|sha| is_sha256(sha)), "{} is damaged", path.display());
    Ok(kept)
}

/// The copies in the store: their SHA-256 and size.
fn copies(base: &Path) -> HashMap<String, u64> {
    let files = fs::read_dir(store(base)).into_iter().flatten().flatten();
    files
        .filter_map(|file| Some((file.file_name().into_string().ok().filter(|name| is_sha256(name))?, file.metadata().ok()?.len())))
        .collect()
}

impl Kept {
    /// The bytes that are still needed.
    fn needed(&self) -> BTreeSet<&String> {
        let changes = self.changes.iter().filter(|change| change.bytes).flat_map(|change| &change.files);
        let changes = changes.filter(|file| file.before != file.after).filter_map(|file| file.before.as_ref());
        changes.chain(self.versions.iter().flat_map(|one| one.files.values())).collect()
    }

    /// Writes the list, with what is over the limits `most` left out, and deletes the copies nothing needs any more.
    fn save(&mut self, base: &Path, most: u64) -> Result<()> {
        self.changes.drain(..self.changes.len().saturating_sub(MOST_CHANGES));
        let there = copies(base);
        while self.needed().iter().filter_map(|sha| there.get(*sha)).sum::<u64>() > most {
            if self.changes.is_empty() {
                let oldest = (0..self.versions.len()).min_by_key(|at| self.versions[*at].at).context("Nothing is left to let go")?;
                self.versions.remove(oldest);
            } else {
                self.changes.remove(0);
            }
        }
        let needed: BTreeSet<String> = self.needed().into_iter().cloned().collect();
        if self.changes.is_empty() && self.versions.is_empty() {
            let _ = fs::remove_file(store(base).join(INDEX));
        } else {
            crate::settings::atomic_write(&store(base).join(INDEX), &serde_json::to_vec(self)?)?;
        }
        for sha in there.keys().filter(|sha| !needed.contains(*sha)) {
            let _ = fs::remove_file(store(base).join(sha));
        }
        let _ = fs::remove_dir(store(base));
        Ok(())
    }
}

/// What the page shows for the mods folder `dir`. Of a list nobody can read, the size alone: it can be emptied.
pub fn summary(base: &Path, dir: &Path) -> Summary {
    let kept = load(base).unwrap_or_default();
    let there = load_manifest(dir).unwrap_or_default().mods;
    let undo = kept.changes.iter().rfind(|change| change.dir == dir).map(|change| Last { what: change.what, name: change.name.clone() });
    let mut versions: Vec<Older> = kept
        .versions
        .into_iter()
        .filter(|one| one.dir == dir && there.contains_key(&one.id))
        .map(|one| Older { id: one.id, name: one.name, version: one.record.version, at: one.at })
        .collect();
    versions.sort_by_key(|one| std::cmp::Reverse(one.at));
    Summary { undo, versions, bytes: copies(base).values().sum(), most: MOST_BYTES }
}

/// Empties it, a list nobody can read too. The mods stay as they are.
pub fn clear(base: &Path) -> Result<()> {
    Kept::default().save(base, 0)
}

/// The changes made in `dir` can no longer be taken back: something else changed it since (another profile). The versions stay.
pub fn forget_changes(base: &Path, dir: &Path) {
    if let Ok(mut kept) = load(base)
        && kept.changes.iter().any(|change| change.dir == dir)
    {
        kept.changes.retain(|change| change.dir != dir);
        let _ = kept.save(base, MOST_BYTES);
    }
}

/// Copies the file `path` into the store, and gives its SHA-256.
fn keep(base: &Path, path: &Path) -> Result<String> {
    let store = store(base);
    fs::create_dir_all(&store).with_context(|| format!("Creating {}", store.display()))?;
    let (copy, sha) = stage(File::open(path)?, &store, &path.display().to_string())?;
    let to = store.join(&sha);
    if !to.is_file() {
        copy.persist(&to).with_context(|| format!("Writing {}", to.display()))?;
    }
    Ok(sha)
}

// --------------------------------------------------------------------------------------------------------- a change

/// What a change may touch.
#[derive(Default)]
pub struct Touches {
    /// The mods of the launcher's record.
    pub ids: Vec<String>,
    /// Files of the mods folder.
    pub names: Vec<String>,
    /// It only turns them on or off: no copy is made.
    pub moves_only: bool,
}

/// The mod `id` of the record.
pub fn of_mod(id: &str) -> Touches {
    Touches { ids: vec![id.to_owned()], ..Touches::default() }
}

pub fn of_files(names: &[String]) -> Touches {
    Touches { names: names.to_vec(), ..Touches::default() }
}

/// The names a file of the mods folder can be there under.
fn on_or_off(name: &str) -> Vec<String> {
    let suffixes: &[&str] = if switch::loadable(name) { &["", ".disabled", ".off"] } else { &[""] };
    suffixes.iter().map(|suffix| format!("{name}{suffix}")).collect()
}

/// The name the game would load a file of [`on_or_off`] by.
fn loaded_by(name: &str) -> &str {
    if import::is_parked(name) { name.rsplit_once('.').map_or(name, |(name, _)| name) } else { name }
}

fn is_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

fn sha_at(dir: &Path, name: &str) -> Result<Option<String>> {
    let path = dir.join(safe_relative(name)?);
    Ok(is_file(&path).then(|| file_hash(&path).with_context(|| format!("Reading {}", path.display()))).transpose()?)
}

struct Before {
    records: BTreeMap<String, Installed>,
    files: BTreeMap<String, Option<String>>,
}

impl Before {
    fn take(base: &Path, dir: &Path, touches: &Touches) -> Result<Self> {
        let records = load_manifest(dir)?.mods;
        let of_mods = touches.ids.iter().filter_map(|id| records.get(id)).flat_map(|one| &one.files).map(|file| &file.path);
        let names: BTreeSet<String> = of_mods.chain(&touches.names).flat_map(|name| on_or_off(name)).collect();
        let mut total = 0;
        for name in names.iter().filter(|_| !touches.moves_only) {
            total += fs::symlink_metadata(dir.join(safe_relative(name)?)).map_or(0, |meta| meta.len());
        }
        ensure!(total <= MOST_BYTES, "Too large to keep");
        let mut files = BTreeMap::new();
        for name in names {
            let path = dir.join(safe_relative(&name)?);
            let sha = if !is_file(&path) {
                None
            } else if touches.moves_only {
                sha_at(dir, &name)?
            } else {
                Some(keep(base, &path)?)
            };
            files.insert(name, sha);
        }
        Ok(Self { records, files })
    }

    /// Compares with what is there now, and adds the change to the list.
    fn note(mut self, base: &Path, dir: &Path, what: What, name: &str, touches: &Touches, most: u64) -> Result<()> {
        let mut now = load_manifest(dir)?.mods;
        let ids: BTreeSet<String> = self.records.keys().chain(now.keys()).filter(|id| self.records.get(*id) != now.get(*id)).cloned().collect();
        for file in ids.iter().filter_map(|id| now.get(id)).flat_map(|one| &one.files) {
            for name in on_or_off(&file.path) {
                self.files.entry(name).or_insert(None);
            }
        }
        let mut files = Vec::new();
        for (path, before) in &self.files {
            let after = sha_at(dir, path)?;
            if *before != after {
                files.push(Touched { path: path.clone(), before: before.clone(), after });
            }
        }
        let mut kept = load(base)?;
        if !touches.moves_only {
            kept.versions.extend(ids.iter().filter_map(|id| self.version_of(id, dir, now.get(id)?)));
            // The one replaced last is the one before.
            let mut known = BTreeSet::new();
            kept.versions.reverse();
            kept.versions.retain(|one| known.insert((one.dir.clone(), one.id.clone())));
            kept.versions.reverse();
        }
        let records: BTreeMap<String, Line> =
            ids.into_iter().map(|id| (id.clone(), Line { before: self.records.remove(&id), after: now.remove(&id) })).collect();
        if !files.is_empty() || !records.is_empty() {
            let updated = what == What::Install && records.values().any(|line| line.before.is_some());
            let what = if updated { What::Update } else { what };
            kept.changes.push(Change { what, name: name.to_owned(), dir: dir.to_owned(), files, records, bytes: !touches.moves_only });
        }
        kept.save(base, most)
    }

    /// The mod `id` as it was, when what it is made of is another now and every file of it was there.
    fn version_of(&self, id: &str, dir: &Path, now: &Installed) -> Option<Version> {
        let record = self.records.get(id)?;
        let made_of = |one: &Installed| -> BTreeMap<String, String> {
            one.files.iter().filter(|file| !file.setting && !import::is_setting(&file.path)).map(|file| (file.path.to_lowercase(), file.sha256.to_lowercase())).collect()
        };
        if made_of(record) == made_of(now) {
            return None;
        }
        let mut files = BTreeMap::new();
        for file in &record.files {
            let sha = on_or_off(&file.path).iter().find_map(|name| self.files.get(name)?.clone());
            match sha {
                Some(sha) if file.setting || !is_code(&file.path) || sha.eq_ignore_ascii_case(&file.sha256) => files.insert(file.path.clone(), sha),
                None if file.setting => None,
                _ => return None,
            };
        }
        let name = record.imported.as_ref().map_or_else(|| super::name_of(id), |origin| origin.name.clone());
        Some(Version { dir: dir.to_owned(), id: id.to_owned(), name, record: record.clone(), files, at: seconds_now() })
    }
}

pub(super) fn seconds_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// What a mod is made of, on or off: never left as it is when it is not the one that is expected.
fn is_code(name: &str) -> bool {
    import::is_code(name) || import::is_parked(name)
}

/// Makes a change in `dir` and remembers how it was before. `name` is the mod's, for the page.
pub fn change(base: &Path, dir: &Path, what: What, name: &str, touches: &Touches, action: impl FnOnce() -> Result<Vec<String>>) -> Result<Vec<String>> {
    change_within(base, dir, (what, name), touches, MOST_BYTES, action)
}

fn change_within(
    base: &Path,
    dir: &Path,
    (what, name): (What, &str),
    touches: &Touches,
    most: u64,
    action: impl FnOnce() -> Result<Vec<String>>,
) -> Result<Vec<String>> {
    let before = Before::take(base, dir, touches);
    let done = action();
    if done.is_err() {
        // What it copied is of no use.
        if let Ok(mut kept) = load(base) {
            let _ = kept.save(base, most);
        }
        return done;
    }
    if before.and_then(|before| before.note(base, dir, what, name, touches, most)).is_err() {
        // The ones before it would be taken back over this one.
        forget_changes(base, dir);
    }
    done
}

// ------------------------------------------------------------------------------------------------------- and back

/// A copy of the store, written beside its place `to` and not in it yet.
fn bring(base: &Path, sha: &str, dir: &Path, to: &str, made: &mut Vec<PathBuf>) -> Result<Staged> {
    let rel = safe_relative(to)?;
    for missing in missing_dirs(dir, &rel) {
        fs::create_dir(dir.join(&missing)).with_context(|| format!("Creating {}", missing.display()))?;
        made.push(missing);
    }
    let target = dir.join(&rel);
    let folder = target.parent().context("A file of the mod has no folder")?;
    ensure!(within(&fs::canonicalize(folder)?, &fs::canonicalize(dir)?), "{to} leads out of the mods folder");
    let source = File::open(store(base).join(sha)).with_context(|| format!("The copy of {to} is gone"))?;
    let (file, is): (NamedTempFile, String) = stage(source, folder, to)?;
    ensure!(is.eq_ignore_ascii_case(sha), "The copy of {to} is damaged: nothing was changed");
    Ok(Staged { file, target, loadable: switch::loadable(to) || import::is_parked(to) })
}

/// Takes `leaving` out of the mods folder and puts the copies `coming` (their SHA-256 and place) in, then `save`: all of it, or nothing.
fn exchange(base: &Path, dir: &Path, leaving: Vec<PathBuf>, coming: &[(String, String)], save: impl FnOnce(&[PathBuf]) -> Result<()>) -> Result<()> {
    let mut made = Vec::new();
    let done = (|| {
        let staged = coming.iter().map(|(sha, to)| bring(base, sha, dir, to, &mut made)).collect::<Result<Vec<_>>>()?;
        import::exchange(dir, leaving, staged, &mut |_| Ok(()), || save(&made))
    })();
    if done.is_err() {
        remove_empty(dir, &made);
    }
    done
}

/// Takes the last change made in `dir` back. Gives the files that stay because they were changed since.
pub fn undo(base: &Path, dir: &Path) -> Result<Vec<String>> {
    let mut kept = load(base)?;
    let at = kept.changes.iter().rposition(|change| change.dir == dir).context("There is nothing to take back")?;
    let change = kept.changes.remove(at);
    let mut manifest = load_manifest(dir)?;
    for (id, line) in &change.records {
        ensure!(manifest.mods.get(id) == line.after.as_ref(), SINCE);
    }
    let (mut same, mut stay) = (Vec::new(), Vec::new());
    for file in &change.files {
        let now = sha_at(dir, &file.path)?;
        if now == file.after {
            // Nothing else may be at the place of a file that comes back (a folder, a link).
            ensure!(now.is_some() || fs::symlink_metadata(dir.join(safe_relative(&file.path)?)).is_err(), SINCE);
            same.push(file);
        } else if is_code(&file.path) {
            return Err(anyhow::anyhow!("{SINCE} ({})", file.path));
        } else if now.is_some() {
            stay.push(file.path.clone());
        } else {
            same.push(file);
        }
    }
    let mut ours: Vec<PathBuf> = Vec::new();
    for (id, line) in &change.records {
        ours.extend(line.after.iter().flat_map(|one| &one.dirs).filter_map(|folder| safe_relative(folder).ok()));
        match &line.before {
            Some(before) => manifest.mods.insert(id.clone(), before.clone()),
            None => manifest.mods.remove(id),
        };
    }
    let save = || if change.records.is_empty() { Ok(()) } else { save_manifest(dir, &manifest) };
    if change.bytes {
        let leaving = same.iter().filter(|file| file.after.is_some()).map(|file| Ok(dir.join(safe_relative(&file.path)?))).collect::<Result<Vec<_>>>()?;
        let leaving = leaving.into_iter().filter(|path| is_file(path)).collect();
        let coming: Vec<(String, String)> = same.iter().filter_map(|file| Some((file.before.clone()?, file.path.clone()))).collect();
        exchange(base, dir, leaving, &coming, |_| save())?;
        // Only those that are empty go; a folder another mod has files in is not.
        remove_empty(dir, &ours);
    } else {
        let mut moves = Vec::new();
        for file in same.iter().filter(|file| file.after.is_some() && file.before.is_none()) {
            let mut gone = same.iter().filter(|other| other.after.is_none() && other.before == file.after);
            let was = gone.find(|other| loaded_by(&other.path) == loaded_by(&file.path)).context(SINCE)?;
            moves.push((dir.join(safe_relative(&file.path)?), dir.join(safe_relative(&was.path)?)));
        }
        switch::apply(&moves, save)?;
    }
    // The version that is there again is no longer the one before.
    kept.versions.retain(|one| one.dir != dir || !change.records.get(&one.id).is_some_and(|line| line.before.as_ref() == Some(&one.record)));
    kept.save(base, MOST_BYTES)?;
    Ok(stay)
}

/// Puts the version of mod `id` from before its last update back. The player's settings stay as they are, and the version that leaves is kept in its turn
/// (it is called through [`change`]). Gives the files that stay because they were changed.
pub fn go_back(base: &Path, dir: &Path, id: &str) -> Result<Vec<String>> {
    let kept = load(base)?;
    let version = kept.versions.into_iter().find(|one| one.dir == dir && one.id == id).context("That version is no longer kept")?;
    let mut manifest = load_manifest(dir)?;
    let present = manifest.mods.get(id).cloned().with_context(|| format!("{} is no longer installed", version.name))?;
    let off = import::is_off(dir, &present);
    let own = |name: &str| present.files.iter().find(|file| file.path.eq_ignore_ascii_case(name));
    let others: BTreeSet<String> =
        manifest.mods.iter().filter(|(other, _)| *other != id).flat_map(|(_, one)| &one.files).map(|file| file.path.to_lowercase()).collect();

    let (mut coming, mut files, mut settings) = (Vec::new(), Vec::new(), BTreeSet::new());
    for file in &version.record.files {
        let there = place(dir, &safe_relative(&file.path)?);
        let is_there = fs::symlink_metadata(&there).is_ok();
        // Settings the player changed are theirs.
        if is_there && import::is_setting(&file.path) && own(&file.path).is_none_or(|file| !import::is_as_written(&there, file)) {
            settings.insert(file.path.to_lowercase());
            files.extend(own(&file.path).map(|file| Written { setting: true, ..file.clone() }));
            continue;
        }
        let Some(sha) = version.files.get(&file.path) else { continue };
        ensure!(!others.contains(&file.path.to_lowercase()), "[other-mod] {} is another mod's file: nothing was changed", file.path);
        ensure!(!is_there || own(&file.path).is_some() && is_file(&there), "{} is in the mods folder and is not this mod's: nothing was changed", file.path);
        let to = if off && switch::loadable(&file.path) { format!("{}.disabled", file.path) } else { file.path.clone() };
        coming.push((sha.clone(), to));
        files.push(Written { sha256: sha.clone(), ..file.clone() });
    }
    let replaced: BTreeSet<String> = files.iter().map(|file| file.path.to_lowercase()).collect();
    let (mut leaving, mut stay) = (Vec::new(), Vec::new());
    for file in present.files.iter().filter(|file| !settings.contains(&file.path.to_lowercase())) {
        let there = place(dir, &safe_relative(&file.path)?);
        if !is_file(&there) {
            continue;
        }
        if replaced.contains(&file.path.to_lowercase()) || import::is_as_written(&there, file) { leaving.push(there) } else { stay.push(file.path.clone()) }
    }
    let record = Installed { files, ..version.record };
    exchange(base, dir, leaving, &coming, |made| {
        let mut record = record;
        for folder in made.iter().map(|rel| slashed(rel)).chain(present.dirs.iter().cloned()) {
            if !record.dirs.contains(&folder) {
                record.dirs.push(folder);
            }
        }
        manifest.mods.insert(id.to_owned(), record);
        save_manifest(dir, &manifest)
    })?;
    Ok(stay)
}

// (The limit of one file is the install's own.)
const _: () = assert!(MAX_MEMBER < MOST_BYTES);

#[cfg(test)]
mod tests {
    use super::{
        super::{
            Mod, State, install, remove, report_for,
            tests::{Served, entry, file_asset, listing},
        },
        *,
    };

    struct World {
        _temp: tempfile::TempDir,
        base: PathBuf,
        dir: PathBuf,
    }

    fn world() -> World {
        let temp = tempfile::tempdir().unwrap();
        let (base, dir) = (temp.path().join("launcher"), temp.path().join("mods"));
        fs::create_dir_all(&dir).unwrap();
        World { base, dir, _temp: temp }
    }

    impl World {
        fn put(&self, name: &str, body: &[u8]) {
            let path = self.dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.dir.join(name)).unwrap()
        }

        fn mods(&self) -> Vec<String> {
            listing(&self.dir).into_iter().filter(|name| name != super::super::MANIFEST).collect()
        }

        fn change(&self, what: What, touches: &Touches, action: impl FnOnce() -> Result<Vec<String>>) -> Vec<String> {
            change(&self.base, &self.dir, what, "Sample", touches, action).unwrap()
        }

        /// Installs, or updates, the mod `sample` as the version `tag`.
        fn install(&self, tag: &str) -> Mod {
            let (code, data) = (format!("code {tag}"), format!("data {tag}"));
            let files = [("sample.dll", code.as_bytes()), ("sample.dat", data.as_bytes()), ("only.dat", b"first".as_slice())];
            let take = if tag == "v1" { 3 } else { 2 };
            let assets = files[..take].iter().map(|(name, body)| file_asset(name, body, &format!("{}{name}", if name.ends_with("dll") { "" } else { "sample/" })));
            let sample = Mod { version: tag.to_owned(), ..entry("sample", assets.collect()) };
            self.change(What::Install, &ids(), || install(&sample, &self.dir, &mut Served::new(&files).fetch()));
            sample
        }

        fn switch(&self, on: bool) {
            let names = vec!["sample.dll".to_owned()];
            let touches = Touches { names: names.clone(), moves_only: true, ..Touches::default() };
            self.change(if on { What::On } else { What::Off }, &touches, || switch::set(&self.dir, &names, on).map(|()| Vec::new()));
        }

        fn undo(&self) -> Result<Vec<String>> {
            undo(&self.base, &self.dir)
        }

        fn last(&self) -> Option<What> {
            summary(&self.base, &self.dir).undo.map(|last| last.what)
        }

        /// Everything in the mods folder with its bytes, the record too.
        fn all(&self) -> Vec<(String, Vec<u8>)> {
            listing(&self.dir).into_iter().map(|name| (name.clone(), fs::read(self.dir.join(&name)).unwrap_or_default())).collect()
        }
    }

    fn ids() -> Touches {
        of_mod("sample")
    }

    #[test]
    fn each_change_is_taken_back_exactly_one_after_the_other() {
        let world = world();
        world.put("mine.asi", b"by hand");
        let mut seen = vec![world.all()];
        world.install("v1");
        seen.push(world.all());
        world.install("v2");
        seen.push(world.all());
        assert_eq!(world.last(), Some(What::Update));
        world.switch(false);
        seen.push(world.all());
        world.install("v3");
        seen.push(world.all());
        world.switch(true);
        seen.push(world.all());
        world.change(What::Remove, &ids(), || remove("sample", &world.dir));
        assert_eq!(world.mods(), ["mine.asi"]);
        assert_eq!(world.last(), Some(What::Remove));
        for was in seen.into_iter().rev() {
            assert!(world.undo().unwrap().is_empty());
            assert!(world.all() == was, "{:?}", world.mods());
        }
        assert_eq!(world.last(), None);
        assert!(world.undo().is_err());
        assert!(!store(&world.base).exists(), "nothing is kept for nothing");
    }

    #[test]
    fn code_that_is_another_one_since_is_never_replaced() {
        let world = world();
        world.install("v1");
        world.install("v2");
        world.put("sample.dll", b"mine");
        let before = world.all();
        let error = world.undo().unwrap_err().to_string();
        assert!(error.starts_with("[mod-since]"), "{error}");
        assert!(world.all() == before);
        // As it was, it can be taken back.
        world.put("sample.dll", b"code v2");
        world.undo().unwrap();
        assert_eq!(world.read("sample.dll"), "code v1");
        // A folder where a file comes back.
        world.change(What::Remove, &ids(), || remove("sample", &world.dir));
        fs::create_dir(world.dir.join("sample.dll")).unwrap();
        assert!(world.undo().is_err());
        assert_eq!(world.mods(), ["sample.dll/"]);
    }

    #[test]
    fn what_the_mod_or_the_player_wrote_since_stays() {
        let world = world();
        world.install("v1");
        world.put("sample/sample.dat", b"changed");
        world.put("sample/own.log", b"log");
        assert_eq!(world.undo().unwrap(), ["sample/sample.dat"]);
        assert_eq!(world.mods(), ["sample/", "sample/own.log", "sample/sample.dat"]);
        assert!(load_manifest(&world.dir).unwrap().mods.is_empty());
    }

    #[test]
    fn a_damaged_copy_changes_nothing() {
        let world = world();
        world.install("v1");
        world.install("v2");
        let before = world.all();
        for sha in copies(&world.base).into_keys() {
            fs::write(store(&world.base).join(sha), b"damaged").unwrap();
        }
        assert!(world.undo().unwrap_err().to_string().contains("damaged"));
        assert!(go_back(&world.base, &world.dir, "sample").is_err());
        assert!(world.all() == before);
    }

    #[test]
    fn the_version_before_an_update_comes_back_and_the_other_one_is_kept() {
        let world = world();
        world.install("v1");
        assert!(summary(&world.base, &world.dir).versions.is_empty());
        let v2 = world.install("v2");
        let kept = || summary(&world.base, &world.dir).versions.into_iter().map(|one| (one.id, one.version)).collect::<Vec<_>>();
        assert_eq!(kept(), [("sample".to_owned(), "v1".to_owned())]);
        // Turned off and on, it is still there.
        world.switch(false);
        let back = || world.change(What::Back, &ids(), || go_back(&world.base, &world.dir, "sample"));
        back();
        assert_eq!(world.mods(), ["sample.dll.disabled", "sample/", "sample/only.dat", "sample/sample.dat"], "it stays off");
        assert_eq!((world.read("sample.dll.disabled"), world.read("sample/sample.dat")), ("code v1".into(), "data v1".into()));
        let status = report_for(std::slice::from_ref(&v2), &world.dir).unwrap().mods.remove(0);
        assert_eq!((status.state, status.installed_version.as_deref()), (State::Update, Some("v1")));
        assert_eq!(kept(), [("sample".to_owned(), "v2".to_owned())]);
        back();
        assert_eq!(world.mods(), ["sample.dll.disabled", "sample/", "sample/sample.dat"]);
        assert_eq!(kept(), [("sample".to_owned(), "v1".to_owned())]);
        world.undo().unwrap();
        assert_eq!(world.read("sample.dll.disabled"), "code v1");
        // Once the mod is gone, so is the way back to its version.
        world.change(What::Remove, &ids(), || remove("sample", &world.dir));
        assert!(kept().is_empty());
        assert!(go_back(&world.base, &world.dir, "sample").is_err());
    }

    #[test]
    fn a_version_never_comes_back_over_a_file_that_is_not_the_mods() {
        let world = world();
        world.install("v1");
        world.install("v2");
        world.put("sample/only.dat", b"another's");
        let before = world.all();
        assert!(go_back(&world.base, &world.dir, "sample").unwrap_err().to_string().contains("not this mod's"));
        assert!(world.all() == before);
    }

    #[test]
    fn it_stays_within_its_limits_and_can_be_emptied() {
        let world = world();
        for turn in 0..MOST_CHANGES + 3 {
            world.install(&format!("v{}", turn + 1));
        }
        assert_eq!(load(&world.base).unwrap().changes.len(), MOST_CHANGES);
        let taken = summary(&world.base, &world.dir).bytes;
        assert!(taken > 0);
        // With less room, the oldest changes go, then the version.
        let mut kept = load(&world.base).unwrap();
        kept.save(&world.base, taken / 2).unwrap();
        let (left, now) = (load(&world.base).unwrap(), summary(&world.base, &world.dir));
        assert!(left.changes.len() < MOST_CHANGES && !left.versions.is_empty() && now.bytes <= taken / 2, "{now:?}");
        kept.save(&world.base, 1).unwrap();
        assert_eq!(summary(&world.base, &world.dir), Summary { undo: None, versions: vec![], bytes: 0, most: MOST_BYTES });
        world.install("v99");
        let mods = world.all();
        fs::write(store(&world.base).join(INDEX), "{").unwrap();
        fs::write(store(&world.base).join("the player's.txt"), "{").unwrap();
        assert_eq!(world.last(), None);
        clear(&world.base).unwrap();
        assert_eq!(listing(&store(&world.base)), ["the player's.txt"], "only what is its own");
        assert!(world.all() == mods);
    }

    /// The change is the player's wish, and is made; only the way back is missing.
    #[test]
    fn without_a_list_that_can_be_read_a_change_is_made_all_the_same() {
        let world = world();
        world.install("v1");
        fs::write(store(&world.base).join(INDEX), "{").unwrap();
        world.install("v2");
        assert_eq!(world.read("sample.dll"), "code v2");
        assert_eq!(world.last(), None);
    }

    #[test]
    fn a_change_that_fails_is_not_one_to_take_back() {
        let world = world();
        world.install("v1");
        let error = change(&world.base, &world.dir, What::Remove, "Sample", &ids(), || anyhow::bail!("no")).unwrap_err();
        assert_eq!(error.to_string(), "no");
        assert_eq!(world.last(), Some(What::Install));
        assert!(copies(&world.base).is_empty(), "its copies are gone: an install has nothing from before");
        forget_changes(&world.base, &world.dir);
        assert_eq!(world.last(), None);
    }

    #[test]
    fn each_mods_folder_has_its_own_last_change() {
        let world = world();
        world.install("v1");
        let other = world.dir.with_file_name("other");
        fs::create_dir(&other).unwrap();
        assert!(undo(&world.base, &other).is_err());
        assert_eq!(summary(&world.base, &other).undo, None);
        assert_eq!(world.last(), Some(What::Install));
    }
}
