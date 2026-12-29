//! Generations of a cache folder: one folder per generation of what the
//! entries depend on (for the shader cache, the translator and its settings),
//! so that the entries of a generation no build reads any more can be removed
//! as a whole, without reading their keys.
//!
//! - Each generation's folder is `<prefix><id>` under the root (`id`: exactly
//!   [`Policy::id_hex`] lowercase hex digits), with a mark ([`MARK`]) that says
//!   when the source of the program that uses it was made ([`Mark::made_at`],
//!   seconds since 1970) and when a process last started on it
//!   ([`Mark::used`]). [`enter`] makes the folder and writes the mark.
//! - [`sweep`] removes the folders of other generations that are older (made
//!   from an older source than the caller's) and not used for [`Policy::grace`]
//!   seconds, and the entries of the layout before generations (folders of two
//!   hex digits right under the root holding only entry files, `Cache::path_for`,
//!   all of one older build) when none of those folders changed for the same
//!   wait. A generation of the same source or of a newer one is never removed:
//!   an older program sharing the folder does not remove a newer one's
//!   entries, and the same program with another translator setting keeps both.
//!   Nothing is swept when the root itself is a link or a junction.
//! - A process that uses the root holds [`LOCK`] shared ([`hold`]) once it has
//!   entered its generation, for the rest of its life; [`sweep`] removes
//!   nothing unless it gets the lock alone. Between [`enter`] and [`hold`] the
//!   lock does not protect the process' generation: its mark, just written
//!   (used now), does, and the mark is read again once the folder is in the
//!   bin, which puts back a folder a process entered meanwhile. What is left of
//!   that window (a process entering between that second read and the delete)
//!   costs that process its translations, translated again, never a wrong one.
//! - A folder is first renamed into a `.trash-*` folder, then deleted: on
//!   Windows a folder with a file open in it cannot be renamed, so a folder
//!   another process still reads (a program from before the lock) is left as it
//!   is, and nothing of it is deleted. Of the layout before generations, every
//!   folder is moved or none (the moved ones are put back). The `.trash-*`
//!   folders an earlier sweep left are emptied first.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// The lock file at the root: held shared by every process that uses the root,
/// alone by a sweep.
pub const LOCK: &str = "in-use.lock";
/// The mark in a generation's folder.
pub const MARK: &str = "generation.txt";
/// The start of a folder a sweep is deleting.
const TRASH: &str = ".trash-";
/// What [`Swept::removed`] calls the layout before generations.
pub const LEGACY: &str = "layout before generations";

/// What a generation's [`MARK`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    /// When the source of the program that made the generation was made
    /// (seconds since 1970; 0: not known, older than any other).
    pub made_at: u64,
    /// When a process last started on the generation (seconds since 1970).
    pub used: u64,
}

impl Mark {
    fn text(&self) -> String {
        format!("made_at {}\nused {}\n", self.made_at, self.used)
    }

    fn parse(text: &str) -> Option<Mark> {
        let mut made_at = None;
        let mut used = None;
        for line in text.lines() {
            match line.split_once(' ') {
                Some(("made_at", v)) => made_at = v.trim().parse().ok(),
                Some(("used", v)) => used = v.trim().parse().ok(),
                _ => {}
            }
        }
        Some(Mark {
            made_at: made_at?,
            used: used?,
        })
    }
}

/// Makes the folder of generation `name` under `root` and writes its mark
/// (`made_at`, used `now`): the folder's path. The mark is written to a
/// temporary file and renamed into place; a mark that cannot be written is
/// not an error (the folder is then taken as used when it was last changed).
pub fn enter(root: &Path, name: &str, made_at: u64, now: u64) -> io::Result<PathBuf> {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{MARK}.tmp-{}", std::process::id()));
    let written = std::fs::write(&tmp, Mark { made_at, used: now }.text())
        .and_then(|()| std::fs::rename(&tmp, dir.join(MARK)));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(dir)
}

/// The mark of the generation folder `dir`; without a readable one, made at 0
/// (older than any other) and used when the folder was last changed.
pub fn mark_of(dir: &Path) -> Mark {
    std::fs::read_to_string(dir.join(MARK))
        .ok()
        .and_then(|t| Mark::parse(&t))
        .unwrap_or_else(|| Mark {
            made_at: 0,
            used: modified(dir),
        })
}

/// The root's lock held shared: while it lives, no other process sweeps the
/// root.
#[derive(Debug)]
pub struct Holder(#[allow(dead_code)] File);

/// Holds the root's [`LOCK`] shared, waiting while another process sweeps.
pub fn hold(root: &Path) -> io::Result<Holder> {
    let file = lock_file(root)?;
    file.lock_shared()?;
    Ok(Holder(file))
}

fn lock_file(root: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(LOCK))
}

/// What a sweep removes.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// The start of a generation's folder name.
    pub prefix: &'static str,
    /// How many lowercase hex digits follow it: a folder of another name is
    /// not a generation, and is left.
    pub id_hex: usize,
    /// When the caller's source was made ([`Mark::made_at`]).
    pub made_at: u64,
    /// Now, seconds since 1970.
    pub now: u64,
    /// How long a generation goes unused before it may be removed, in seconds.
    pub grace: u64,
    /// Those of the newest source among them are kept all the same: the
    /// version just before the caller's, which the player may go back to.
    pub spares_newest: bool,
}

impl Policy {
    /// Whether `name` is a generation's folder name.
    fn is_generation(&self, name: &str) -> bool {
        name.strip_prefix(self.prefix)
            .is_some_and(|id| id.len() == self.id_hex && id.bytes().all(is_lower_hex))
    }
}

/// What a sweep did.
#[derive(Debug, Default)]
pub struct Swept {
    /// Another process holds the root's lock: nothing was removed.
    pub busy: bool,
    /// The folders removed whole (the layout before generations counting as one).
    pub removed: Vec<String>,
    /// The bytes freed.
    pub freed: u64,
    /// Older folders kept: still used, or of the same or a newer source.
    pub kept: usize,
    /// The folders that could not be removed (a file open in them), and why:
    /// nothing of them was deleted.
    pub refused: Vec<(String, io::Error)>,
    /// The folders moved to the bin of which the system would not delete
    /// everything: their bytes freed are counted, the rest is left in the bin
    /// for the next sweep.
    pub unfinished: Vec<(String, io::Error)>,
    /// [`sweep_unused`]: the folders of an accepted name kept whole because
    /// they hold an entry of a name it does not expect, a link or a junction,
    /// or one that could not be read.
    pub foreign: Vec<String>,
    /// [`sweep_unused`]: an entry dated ahead of the clock by more than
    /// [`AHEAD_MOST`] (its name): nothing was removed.
    pub ahead: Option<String>,
}

/// Removes under `root` the `.trash-*` folders an earlier sweep left, the
/// generations older than the caller's (`current` is its folder's name) and
/// unused for the policy's grace, and the layout before generations under the
/// same wait; nothing if another process holds the root's lock ([`hold`]), and
/// an error if the root is a link or a junction. The lock is held alone while
/// it runs and let go at its end.
pub fn sweep(root: &Path, current: &str, policy: &Policy) -> io::Result<Swept> {
    sweep_after(root, current, policy, &|_| true)
}

/// [`sweep`], which asks `may` right before it removes a generation, with
/// whether the version just before the caller's stays: what says elsewhere
/// that the others are there goes first. None is removed when it answers no.
pub fn sweep_after(root: &Path, current: &str, policy: &Policy, may: &dyn Fn(bool) -> bool) -> io::Result<Swept> {
    if is_link(&std::fs::symlink_metadata(root)?) {
        return Err(io::Error::other(
            "the cache folder is a link or a junction: nothing is removed through it",
        ));
    }
    let lock = lock_file(root)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Ok(Swept {
                busy: true,
                ..Swept::default()
            });
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    let mut swept = Swept::default();
    let mut legacy = Vec::new();
    let mut trash = Vec::new();
    let mut generations = Vec::new();
    for entry in std::fs::read_dir(root)?.flatten() {
        // Only plain folders: never a link or a junction, nor what is behind one.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.is_dir() || is_link(&meta) {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name == current {
            continue;
        }
        if is_our_bin(name) {
            trash.push(entry.path());
        } else if is_fan(name) {
            if holds_entries_only(&entry.path()) {
                legacy.push(entry.path());
            }
        } else if policy.is_generation(name) {
            generations.push((name.to_owned(), entry.path()));
        }
    }
    // The bins first: a bin left behind is nothing anyone reads.
    for dir in trash {
        let bytes = folder_bytes(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        swept.freed += bytes.saturating_sub(folder_bytes(&dir));
    }
    let mut older = Vec::new();
    for (name, dir) in generations {
        let mark = mark_of(&dir);
        if mark.made_at < policy.made_at && unused(mark.used, policy) {
            older.push((mark.made_at, name, dir));
        } else {
            swept.kept += 1;
        }
    }
    let newest = older.iter().map(|&(made_at, ..)| made_at).max();
    let (spared, older): (Vec<_>, Vec<_>) =
        older.into_iter().partition(|&(made_at, ..)| policy.spares_newest && Some(made_at) == newest);
    swept.kept += spared.len();
    if older.is_empty() || may(!spared.is_empty()) {
        for (_, name, dir) in older {
            remove_generation(root, &name, &dir, policy, &mut swept);
        }
    } else {
        swept.kept += older.len();
    }
    if !legacy.is_empty() {
        legacy.sort();
        let used = legacy.iter().map(|d| modified(d)).max().unwrap_or(0);
        if unused(used, policy) {
            if let Some(bin) = to_bin(root, LEGACY, &legacy, &mut swept) {
                empty_bin(&bin, LEGACY, &mut swept);
            }
        } else {
            swept.kept += 1;
        }
    }
    drop(lock);
    Ok(swept)
}

/// What [`sweep_unused`] may remove under a root.
pub struct ByUse<'a> {
    /// Whether a folder right under the root, of this name, may be removed.
    pub folder: &'a dyn Fn(&str) -> bool,
    /// Whether an entry of such a folder is one its owner writes: the path
    /// inside the folder (its parts), whether it is a folder. A folder that
    /// holds any other entry is kept whole ([`Swept::foreign`]).
    pub entry: &'a dyn Fn(&[&str], bool) -> bool,
    /// Now, seconds since 1970.
    pub now: u64,
    /// How long a folder goes unused before it may be removed, in seconds.
    pub grace: u64,
}

/// How far ahead of now a time seen by [`sweep_unused`] may be (a clock a
/// little off, a file system's rounding) before the sweep takes the clock as
/// wrong and removes nothing: five minutes.
pub const AHEAD_MOST: u64 = 300;

/// Removes under `root` the bins an earlier [`sweep_unused`] left and the
/// folders of a name `by` accepts, other than `current`, unused for the grace.
///
/// - A folder is last used at the later of its mark's `used` ([`MARK`],
///   written by [`enter`] when a process starts on it) and the newest time a
///   file or folder in it was changed (without a mark, that time alone). The
///   mark is read first: used within the grace, the folder is kept without
///   going through it.
/// - A folder that holds an entry `by` does not expect, a link or a junction,
///   or one that cannot be read, is kept whole ([`Swept::foreign`]).
/// - A bin is emptied only if its name is exactly the one this sweep gives
///   (`.trash-<process>-<n>`, digits) and every folder in it is a folder `by`
///   accepts, by its name and all it holds; any other is kept whole.
/// - A time ahead of `now` by more than [`AHEAD_MOST`] (an entry of the root,
///   a mark, a file in a folder or a bin gone through) removes nothing at all
///   ([`Swept::ahead`]): every decision is taken before anything is removed.
/// - The same protections as [`sweep`]: nothing if another process holds the
///   root's lock ([`hold`]), an error if the root is a link or a junction,
///   never a link or a junction under it, each folder moved into a bin before
///   it is deleted (not moved: a file open in it, kept whole), its mark read
///   again there and the folder put back if a process entered it meanwhile.
pub fn sweep_unused(root: &Path, current: &str, by: &ByUse<'_>) -> io::Result<Swept> {
    if is_link(&std::fs::symlink_metadata(root)?) {
        return Err(io::Error::other(
            "the cache folder is a link or a junction: nothing is removed through it",
        ));
    }
    let lock = lock_file(root)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Ok(Swept {
                busy: true,
                ..Swept::default()
            });
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(e),
    }
    let policy = Policy {
        prefix: "",
        id_hex: 0,
        made_at: 0,
        now: by.now,
        grace: by.grace,
        spares_newest: false,
    };
    let ahead_of_now = |at: u64| at > by.now.saturating_add(AHEAD_MOST);
    let ahead = |what: String| -> io::Result<Swept> {
        Ok(Swept {
            ahead: Some(what),
            ..Swept::default()
        })
    };
    let mut swept = Swept::default();
    let mut bins = Vec::new();
    let mut candidates = Vec::new();
    for entry in std::fs::read_dir(root)?.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let name = entry.file_name();
        // The clock: any entry of the root, a file too, changed ahead of now.
        if meta.modified().ok().map(secs_of).is_some_and(ahead_of_now) {
            return ahead(name.to_string_lossy().into_owned());
        }
        // Only plain folders: never a link or a junction, nor what is behind one.
        if !meta.is_dir() || is_link(&meta) {
            continue;
        }
        let Some(name) = name.to_str() else { continue };
        if name == current {
            continue;
        }
        if is_our_bin(name) {
            bins.push((name.to_owned(), entry.path()));
        } else if (by.folder)(name) {
            candidates.push((name.to_owned(), entry.path()));
        }
    }
    // Every decision before anything is removed: a time ahead of now found on
    // the way removes nothing.
    let mut bins_to_empty = Vec::new();
    for (name, bin) in bins {
        match bin_survey(&bin, by) {
            Some(newest) if ahead_of_now(newest) => return ahead(name),
            Some(_) => bins_to_empty.push(bin),
            None => swept.foreign.push(name),
        }
    }
    let mut to_remove = Vec::new();
    for (name, dir) in candidates {
        let mark = std::fs::read_to_string(dir.join(MARK))
            .ok()
            .and_then(|t| Mark::parse(&t));
        let marked = mark.map_or(0, |m| m.used);
        if ahead_of_now(marked) {
            return ahead(format!("{name}/{MARK}"));
        }
        if mark.is_some() && !unused(marked, &policy) {
            // Used within the grace by its mark: not gone through.
            swept.kept += 1;
            continue;
        }
        match survey(&dir, &mut Vec::new(), by.entry) {
            None => swept.foreign.push(name),
            Some(newest) if ahead_of_now(newest) => return ahead(name),
            Some(newest) if unused(marked.max(newest), &policy) => to_remove.push((name, dir)),
            Some(_) => swept.kept += 1,
        }
    }
    for bin in bins_to_empty {
        let bytes = folder_bytes(&bin);
        let _ = std::fs::remove_dir_all(&bin);
        swept.freed += bytes.saturating_sub(folder_bytes(&bin));
    }
    for (name, dir) in to_remove {
        remove_generation(root, &name, &dir, &policy, &mut swept);
    }
    drop(lock);
    Ok(swept)
}

/// Whether `name` is exactly a bin's name as [`to_bin`] gives it:
/// `.trash-<process>-<n>`, both in decimal digits.
fn is_our_bin(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    name.strip_prefix(TRASH)
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(process, n)| digits(process) && digits(n))
}

/// The newest time in the bin `bin` if all it holds is folders `by` accepts,
/// by their names and all they hold ([`survey`]); `None` otherwise (a file, a
/// link or a junction, a folder of another name or holding another entry).
fn bin_survey(bin: &Path, by: &ByUse<'_>) -> Option<u64> {
    let mut newest = modified_no_follow(bin)?;
    for e in std::fs::read_dir(bin).ok()? {
        let e = e.ok()?;
        let meta = std::fs::symlink_metadata(e.path()).ok()?;
        if !meta.is_dir() || is_link(&meta) || !(by.folder)(e.file_name().to_str()?) {
            return None;
        }
        newest = newest.max(survey(&e.path(), &mut Vec::new(), by.entry)?);
    }
    Some(newest)
}

/// The newest time (seconds since 1970) `dir` or anything in it was changed;
/// `None` when it holds an entry `entry` does not expect (`inside`: the path
/// to `dir` from the swept folder), a link or a junction, or cannot be read.
fn survey(dir: &Path, inside: &mut Vec<String>, entry: &dyn Fn(&[&str], bool) -> bool) -> Option<u64> {
    let mut newest = modified_no_follow(dir)?;
    for e in std::fs::read_dir(dir).ok()? {
        let e = e.ok()?;
        let meta = std::fs::symlink_metadata(e.path()).ok()?;
        if is_link(&meta) {
            return None;
        }
        let name = e.file_name().to_str()?.to_owned();
        inside.push(name);
        let parts: Vec<&str> = inside.iter().map(String::as_str).collect();
        let expected = entry(&parts, meta.is_dir());
        let below = if !expected {
            None
        } else if meta.is_dir() {
            survey(&e.path(), inside, entry)
        } else {
            meta.modified().ok().map(secs_of)
        };
        inside.pop();
        newest = newest.max(below?);
    }
    Some(newest)
}

fn secs_of(at: std::time::SystemTime) -> u64 {
    at.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// When `path` itself (a link not followed) was last changed; `None` if not
/// known.
fn modified_no_follow(path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(secs_of)
}

/// Removes the generation folder `dir` (named `name`): into the bin, its mark
/// read again there (a process may have entered it since it was read), put
/// back if it was used within the grace, else deleted.
fn remove_generation(root: &Path, name: &str, dir: &Path, policy: &Policy, swept: &mut Swept) {
    let Some(bin) = to_bin(root, name, &[dir.to_path_buf()], swept) else {
        return;
    };
    let moved = bin.join(name);
    if moved.exists() && !unused(mark_of(&moved).used, policy) {
        if std::fs::rename(&moved, dir).is_ok() {
            let _ = std::fs::remove_dir(&bin);
            swept.kept += 1;
            return;
        }
        // The process that entered it made the folder again meanwhile: what is in the bin is
        // from before that, and no one reads it.
    }
    empty_bin(&bin, name, swept);
}

/// Whether `meta` (read without following links) is a link or a junction.
fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// Whether a generation last used at `used` has gone unused for the grace.
fn unused(used: u64, policy: &Policy) -> bool {
    policy.now.saturating_sub(used) >= policy.grace
}

fn is_lower_hex(b: u8) -> bool {
    matches!(b, b'0'..=b'9' | b'a'..=b'f')
}

/// A folder name of two lowercase hex digits: where the content-addressed
/// cache files its entries (`Cache::path_for`).
fn is_fan(name: &str) -> bool {
    name.len() == 2 && name.bytes().all(is_lower_hex)
}

/// Whether the folder `dir` holds nothing but what the content-addressed cache
/// writes there (`Cache::path_for`, `tempfile_in`): files named by the 62 hex
/// digits after a key's first two, and `.tmp-*` files.
fn holds_entries_only(dir: &Path) -> bool {
    let Ok(mut entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.all(|e| {
        let Ok(e) = e else { return false };
        let name = e.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        let entry = name.len() == 62 && name.bytes().all(is_lower_hex);
        let plain_file =
            std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file() && !is_link(&m));
        plain_file && (entry || name.starts_with(".tmp-"))
    })
}

/// Moves `dirs` into a new `.trash-*` folder under `root`: the bin. If one
/// cannot be moved, those moved are put back, nothing is deleted, and the
/// refusal is noted under `what`.
fn to_bin(root: &Path, what: &str, dirs: &[PathBuf], swept: &mut Swept) -> Option<PathBuf> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let bin = loop {
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let bin = root.join(format!("{TRASH}{}-{n}", std::process::id()));
        match std::fs::create_dir(&bin) {
            Ok(()) => break bin,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                swept.refused.push((what.to_owned(), e));
                return None;
            }
        }
    };
    let mut moved: Vec<(&PathBuf, PathBuf)> = Vec::new();
    for dir in dirs {
        let to = bin.join(dir.file_name().unwrap_or_default());
        match std::fs::rename(dir, &to) {
            Ok(()) => moved.push((dir, to)),
            // Another sweep removed it first.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                for (back, from) in moved {
                    let _ = std::fs::rename(from, back);
                }
                let _ = std::fs::remove_dir(&bin);
                swept.refused.push((what.to_owned(), e));
                return None;
            }
        }
    }
    Some(bin)
}

/// Deletes the bin `bin` holding `what`: its bytes freed counted, and `what`
/// removed only if all of it went (else unfinished, left for the next sweep).
fn empty_bin(bin: &Path, what: &str, swept: &mut Swept) {
    let bytes = folder_bytes(bin);
    let deleted = std::fs::remove_dir_all(bin);
    swept.freed += bytes.saturating_sub(folder_bytes(bin));
    match deleted {
        Ok(()) => swept.removed.push(what.to_owned()),
        Err(e) => swept.unfinished.push((what.to_owned(), e)),
    }
}

/// When `path` was last changed, in seconds since 1970 (0 if not known).
fn modified(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// The bytes of the files under `dir` (links and junctions not followed).
pub fn folder_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| match std::fs::symlink_metadata(e.path()) {
                    Ok(m) if is_link(&m) => 0,
                    Ok(m) if m.is_dir() => folder_bytes(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_800_000_000;

    struct Root(PathBuf);

    impl Root {
        fn new(what: &str) -> Root {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "leonida-generations-{what}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&root).unwrap();
            Root(root)
        }

        /// A generation `name` made at `made_at`, used at `used`, with `files` entries of 100 bytes.
        fn generation(&self, name: &str, made_at: u64, used: u64, files: usize) -> PathBuf {
            let dir = enter(&self.0, name, made_at, used).unwrap();
            for i in 0..files {
                let fan = dir.join(format!("{:02x}", i));
                std::fs::create_dir_all(&fan).unwrap();
                std::fs::write(fan.join(entry(i)), [7u8; 100]).unwrap();
            }
            dir
        }

        /// A folder `fan` of the layout before generations, with one entry of `len` bytes.
        fn legacy(&self, fan: &str, len: usize) {
            std::fs::create_dir_all(self.0.join(fan)).unwrap();
            std::fs::write(self.0.join(fan).join(entry(0)), vec![1u8; len]).unwrap();
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An entry's file name (`Cache::path_for`: 62 hex digits), `i`.
    fn entry(i: usize) -> String {
        format!("{i:062x}")
    }

    /// A generation's folder name, `id` as its 16 hex digits.
    fn gen_name(id: u64) -> String {
        format!("translator-{id:016x}")
    }

    fn policy(made_at: u64) -> Policy {
        Policy {
            prefix: "translator-",
            id_hex: 16,
            made_at,
            now: NOW,
            grace: 3 * DAY,
            spares_newest: false,
        }
    }

    fn no_wait(made_at: u64) -> Policy {
        Policy {
            grace: 0,
            spares_newest: false,
            ..policy(made_at)
        }
    }

    #[test]
    fn a_mark_reads_back() {
        let mark = Mark {
            made_at: 12,
            used: 34,
        };
        assert_eq!(Mark::parse(&mark.text()), Some(mark));
        assert_eq!(Mark::parse("made_at 1\n"), None);
    }

    /// Two translators' entries: the older one's, unused for longer than the wait, is removed with
    /// the bytes it held counted; the current one's entries are left as they were.
    #[test]
    fn an_older_generation_is_removed_and_the_current_one_kept() {
        let root = Root::new("older");
        let old = root.generation(&gen_name(0xa), NOW - 30 * DAY, NOW - 10 * DAY, 3);
        let current = root.generation(&gen_name(0xb), NOW - DAY, NOW, 2);
        let swept = sweep(&root.0, &gen_name(0xb), &policy(NOW - DAY)).unwrap();
        assert!(!swept.busy);
        assert!(!old.exists(), "the older generation is still there");
        assert_eq!(swept.removed, [gen_name(0xa)]);
        assert!(swept.freed >= 300, "freed {}", swept.freed);
        assert!(swept.refused.is_empty() && swept.unfinished.is_empty());
        for i in 0..2 {
            assert_eq!(
                std::fs::read(current.join(format!("{i:02x}")).join(entry(i))).unwrap(),
                [7u8; 100]
            );
        }
        assert_eq!(
            mark_of(&current),
            Mark {
                made_at: NOW - DAY,
                used: NOW
            }
        );
        // Nothing left in the bin.
        let names: Vec<_> = std::fs::read_dir(&root.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(
            names
                .iter()
                .all(|n| !n.to_string_lossy().starts_with(TRASH)),
            "{names:?}"
        );
    }

    /// An older program sharing the folder removes nothing of a newer one's, nor of a generation of
    /// its own source (the same program with another translator setting); an older generation used
    /// within the wait is kept too.
    #[test]
    fn newer_same_and_recent_generations_are_kept() {
        let root = Root::new("kept");
        let newer = root.generation(&gen_name(1), NOW - DAY, NOW - 10 * DAY, 1);
        let same = root.generation(&gen_name(2), NOW - 5 * DAY, NOW - 10 * DAY, 1);
        let recent = root.generation(&gen_name(3), NOW - 30 * DAY, NOW - DAY, 1);
        root.generation(&gen_name(4), NOW - 5 * DAY, NOW, 1);
        let swept = sweep(&root.0, &gen_name(4), &policy(NOW - 5 * DAY)).unwrap();
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.kept, 3);
        assert!(newer.exists() && same.exists() && recent.exists());
    }

    /// Only `translator-` and exactly 16 lowercase hex digits is a generation: folders of other
    /// names, however old their mark, are left.
    #[test]
    fn only_a_name_of_sixteen_hex_digits_is_a_generation() {
        let root = Root::new("names");
        let others = [
            "translator-",
            "translator-0123",
            "translator-0123456789abcdef0",
            "translator-0123456789ABCDEF",
            "translator-0123456789abcdeg",
            "translators-0123456789abcdef",
        ];
        for name in others {
            root.generation(name, 1, 1, 1);
        }
        root.generation(&gen_name(5), NOW, NOW, 0);
        let swept = sweep(&root.0, &gen_name(5), &no_wait(NOW)).unwrap();
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        for name in others {
            assert!(root.0.join(name).join(MARK).is_file(), "{name}");
        }
    }

    /// The entries of the layout before generations (two hex digit folders under the root holding
    /// entry files only) are removed together; other files and folders there are left, and so is a
    /// two hex digit folder holding anything but entries.
    #[test]
    fn the_layout_before_generations_is_removed() {
        let root = Root::new("legacy");
        for fan in ["00", "7f", "ff"] {
            root.legacy(fan, 10);
        }
        std::fs::write(root.0.join("7f").join(".tmp-12-3"), b"").unwrap();
        // Not the cache's: a file of another name, a folder inside.
        std::fs::create_dir_all(root.0.join("aa")).unwrap();
        std::fs::write(root.0.join("aa").join("photo.jpg"), b"mine").unwrap();
        std::fs::create_dir_all(root.0.join("bb").join("sub")).unwrap();
        std::fs::create_dir_all(root.0.join("notes")).unwrap();
        std::fs::write(root.0.join("readme.txt"), b"mine").unwrap();
        root.generation(&gen_name(0xc), NOW, NOW, 1);
        // (the folders were just changed: a wait of 0)
        let swept = sweep(&root.0, &gen_name(0xc), &no_wait(NOW)).unwrap();
        assert_eq!(swept.removed, [LEGACY]);
        assert_eq!(swept.freed, 30);
        for fan in ["00", "7f", "ff"] {
            assert!(!root.0.join(fan).exists(), "{fan}");
        }
        assert!(root.0.join("aa").join("photo.jpg").is_file());
        assert!(root.0.join("bb").join("sub").is_dir());
        assert!(root.0.join("notes").is_dir() && root.0.join("readme.txt").is_file());
        assert!(
            root.0
                .join(gen_name(0xc))
                .join("00")
                .join(entry(0))
                .is_file()
        );
        // Just changed, with the usual wait: kept.
        root.legacy("ab", 1);
        let swept = sweep(
            &root.0,
            &gen_name(0xc),
            &Policy {
                now: modified(&root.0.join("ab")),
                ..policy(NOW)
            },
        )
        .unwrap();
        assert!(swept.removed.is_empty() && root.0.join("ab").exists());
    }

    /// A root that is a junction is not swept at all.
    #[cfg(windows)]
    #[test]
    fn nothing_is_removed_through_a_junction() {
        let root = Root::new("junction");
        let real = root.0.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let old = enter(&real, &gen_name(1), 1, 1).unwrap();
        std::fs::create_dir_all(real.join("00")).unwrap();
        let link = root.0.join("link");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .unwrap();
        assert!(made.status.success(), "mklink: {made:?}");
        let swept = sweep(&link, &gen_name(2), &no_wait(NOW));
        assert!(swept.is_err(), "{swept:?}");
        assert!(old.join(MARK).is_file() && real.join("00").is_dir());
        // (the junction itself, not what it points to)
        std::fs::remove_dir(&link).unwrap();
    }

    /// With another process on the root (its lock held shared), a sweep removes nothing.
    #[test]
    fn nothing_is_removed_while_another_process_holds_the_root() {
        let root = Root::new("busy");
        let old = root.generation(&gen_name(0xa), 1, 1, 1);
        root.generation(&gen_name(0xb), NOW, NOW, 1);
        let other = hold(&root.0).unwrap();
        let swept = sweep(&root.0, &gen_name(0xb), &policy(NOW)).unwrap();
        assert!(swept.busy && swept.removed.is_empty());
        assert!(old.join("00").join(entry(0)).is_file());
        drop(other);
        let swept = sweep(&root.0, &gen_name(0xb), &policy(NOW)).unwrap();
        assert_eq!(swept.removed, [gen_name(0xa)]);
        // A sweep lets the lock go: a process can hold the root after it.
        drop(hold(&root.0).unwrap());
    }

    /// A process that entered a generation after the sweep read its mark (its new mark is found
    /// once the folder is in the bin): the folder is put back as it was.
    #[test]
    fn a_generation_entered_meanwhile_is_put_back() {
        let root = Root::new("entered");
        let dir = root.generation(&gen_name(0xa), 1, NOW - DAY, 2);
        let mut swept = Swept::default();
        // (the sweep's decision, on the mark as it was before the other process entered)
        remove_generation(&root.0, &gen_name(0xa), &dir, &policy(NOW), &mut swept);
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.kept, 1);
        assert!(dir.join("01").join(entry(1)).is_file());
        assert_eq!(mark_of(&dir).used, NOW - DAY);
        let names: Vec<_> = std::fs::read_dir(&root.0)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from(gen_name(0xa))]);
    }

    /// A file open in an older generation (a program from before the lock still reading it): the
    /// folder is not renamed, so nothing of it is deleted, and the refusal is told. Of the layout
    /// before generations, a file open in one folder keeps every folder.
    #[cfg(windows)]
    #[test]
    fn a_locked_file_keeps_its_folder_whole() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = Root::new("locked");
        let old = root.generation(&gen_name(0xa), 1, 1, 3);
        for fan in ["00", "01"] {
            root.legacy(fan, 10);
        }
        root.generation(&gen_name(0xb), NOW, NOW, 1);
        let open_in_old = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(old.join("01").join(entry(1)))
            .unwrap();
        // (a reader as `std` opens files: shared for reading, writing and deleting)
        let open_in_legacy = std::fs::File::open(root.0.join("01").join(entry(0))).unwrap();
        let swept = sweep(&root.0, &gen_name(0xb), &no_wait(NOW)).unwrap();
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.refused.len(), 2, "{:?}", swept.refused);
        assert_eq!(swept.freed, 0);
        for i in 0..3 {
            assert!(
                old.join(format!("{i:02x}")).join(entry(i)).is_file(),
                "entry {i}"
            );
        }
        assert!(
            root.0.join("00").join(entry(0)).is_file()
                && root.0.join("01").join(entry(0)).is_file()
        );
        drop((open_in_old, open_in_legacy));
        let swept = sweep(&root.0, &gen_name(0xb), &no_wait(NOW)).unwrap();
        assert_eq!(swept.removed.len(), 2, "{:?}", swept.refused);
        assert!(!old.exists() && !root.0.join("00").exists());
    }

    /// A bin the system would not delete all of: the bytes freed are counted, the folder is not
    /// counted removed, and what is left stays in the bin.
    #[cfg(windows)]
    #[test]
    fn a_bin_not_deleted_whole_is_not_counted_removed() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = Root::new("unfinished");
        let bin = root.0.join(".trash-x");
        for (fan, len) in [("00", 10), ("01", 20)] {
            std::fs::create_dir_all(bin.join(fan)).unwrap();
            std::fs::write(bin.join(fan).join("x"), vec![0u8; len]).unwrap();
        }
        let open = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(bin.join("01").join("x"))
            .unwrap();
        let mut swept = Swept::default();
        empty_bin(&bin, "g", &mut swept);
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.unfinished.len(), 1);
        assert_eq!(swept.freed, 10);
        assert!(bin.join("01").join("x").is_file());
        drop(open);
    }

    /// The bins a sweep cut short left are emptied first, their bytes counted, beside the rest.
    #[test]
    fn a_bin_left_behind_is_emptied() {
        let root = Root::new("bin");
        let bin = root.0.join(".trash-1-0").join(gen_name(0xd)).join("00");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("x"), [0u8; 42]).unwrap();
        let old = root.generation(&gen_name(0xa), 1, 1, 1);
        root.generation(&gen_name(0xb), NOW, NOW, 0);
        let swept = sweep(&root.0, &gen_name(0xb), &policy(NOW)).unwrap();
        assert!(swept.freed >= 142, "{}", swept.freed);
        assert_eq!(swept.removed, [gen_name(0xa)]);
        assert!(!root.0.join(".trash-1-0").exists() && !old.exists());
    }

    /// A folder that only starts like a bin is not one of the cache's: it stays.
    #[test]
    fn a_folder_that_is_not_a_bin_is_kept() {
        let root = Root::new("notbin");
        std::fs::create_dir_all(root.0.join(".trash-notes")).unwrap();
        root.generation(&gen_name(0xb), NOW, NOW, 0);
        sweep(&root.0, &gen_name(0xb), &policy(NOW)).unwrap();
        assert!(root.0.join(".trash-notes").exists());
    }
}
