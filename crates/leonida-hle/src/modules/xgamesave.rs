//! XGameSave: the user's game saves, kept on the host under the title's
//! data directory, next to persistent local storage (`runtime::Title::
//! saves`), never in the cache. A provider is a folder per user and
//! service configuration, a container a folder in it.
//!
//! An update is all or nothing, as documented: each one writes a complete
//! new version of the container (`v<N>.new/`, unchanged blobs written
//! again), flushed to disk, and one directory rename
//! commits it (`v<N>`); the highest committed version is the container.
//! A crash leaves the old version or the new one, never a mix; the next
//! save removes the leftovers. Deleting a container renames it away first.
//!
//! # What is guaranteed to the player
//!
//! **A save that is whole leaves the disk in two ways only: the title takes it away, having been shown it, or two later
//! ones of its own game are whole on the disk.** Every path of this file keeps to these:
//!
//! - *Whose a version is.* The title's own is the one its game goes on from: the one it wrote or read last in this run, else
//!   the one it was shown last ([`told::Known`]). Any other is not: it came late (a synchronised folder, a second game), could not be
//!   read as the title asked for it, is damaged, or is another build's.
//! - *Replacing.* A save is written whole above every number there is, and looked at, before anything beside it is touched.
//!   One that is refused (too big, no room, a full disk, a folder that takes no file) has changed nothing.
//! - *What is in it.* An update has some of the blobs; the others are those of the title's own version, byte for byte as the
//!   title read or wrote them: they are kept in memory for that ([`Version::data`]), whatever has become of the files. Those
//!   that it was only told of are read, as long as their file is as it was then. Never those of another version, be it the
//!   one before; where neither can be had, or the title knows a part of two versions, the update is refused
//!   ([`Update::ground`]). A blob that the title knows from before and that its own version has not at all is no such part:
//!   it is not in the next save either (the version it is in is set aside, and the title writes all of its blobs at every
//!   save). A title that never asked goes on from what is there. No two versions share a file: what another program writes
//!   into one stays in it.
//! - *Putting away* ([`Update::put_away`]). Then the title's own becomes `v<N>.old-<which took its place>`, which only the
//!   next save removes: it is the save where the new one is damaged after all. Everything else goes to `saves-set-aside` as it
//!   is, and so does the title's own where it was told, the last time it asked, that there is none; the player is told. What
//!   cannot be moved stays where it is, under the new one, and the next save tries again. Nothing is ever deleted there.
//! - *Deleting* a version takes more than its name: that it is the one before the title's own, by the mark in its name, or
//!   that it holds nothing but the files it was seen to hold as it was done with ([`Files`]). A folder that is synchronised
//!   may fill up at any time, and has another PC's saves with the same numbers.
//! - *Taking away* ([`delete`]). What the title was shown is deleted; anything else is set aside the same.
//! - *Refusing.* Only where a save could not be whole, or would hide another build's: the title is told so, and so is the
//!   player.
//! - *Asking* changes nothing on the disk, but for a save of the first layout, which is moved to this one ([`migrate`]).
//! - *Who holds a file delays no save*: Windows then renames no folder, and the new version's files are linked in their
//!   place instead ([`publish`]). A save the title asks for and that cannot be read is waited for, half a second at most;
//!   one that a new save goes on from, [`TITLES_PATIENCE`] on the title's own thread.
//! - *Two games* on the same saves take turns ([`Alone`]), and neither replaces what the other has saved.
//!
//! Names are exact: a version's `manifest` holds the container's name, its
//! display name and the blob names (blob `i` is the file `i`), so case,
//! characters the host forbids, reserved device names and length never
//! reach a file name. Beside it, `blobs` holds the number of blob names
//! (u32 LE): a manifest that lost its tail can still parse, with fewer
//! names, and the count tells it from a whole one; `hash` holds a hash of
//! the manifest's bytes, for one that kept its length but not its end
//! (overwritten with zeros). Both follow the reference build's v1.3.1 fix.
//! Versions written before them have no such files and are read as
//! before; the manifest's own bytes did not change, so builds without them
//! still read new saves. A container's folder is its name made safe (and
//! shortened) plus a hash of the exact name, so names differing only in
//! case get different folders. Offline there is no cloud copy, so nothing
//! ever needs a sync.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsString, c_char, c_void};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::xasync::{self, AsyncBlock, E_INVALIDARG, E_PENDING};
use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, Object, S_OK, add_ref, missing, put, text,
};
use super::{storage, xuser};
use crate::runtime;

pub mod story;
mod told;
use told::{A_LITTLE, Known, READ_PATIENCE, Told};

pub const PROVIDER: Guid = Guid::new(
    0x704c_3f58,
    0xe629,
    0x4cc2,
    [0xb1, 0x97, 0x30, 0x51, 0x1b, 0x99, 0x6f, 0xe2],
);
/// As the title (2026) asks for it; every slot it calls takes
/// the public API's arguments in the same order as under the provider's
/// own id (older titles).
pub const IID_2026: Guid = Guid::new(
    0x1bff_f3af,
    0xf14a,
    0x40a3,
    [0x8e, 0x35, 0x9a, 0xda, 0x90, 0x65, 0x93, 0xf9],
);

pub static OBJECT: Object = Object::new("game save", &VTABLE);
pub const INTERFACES: &[Interface] =
    &[(PROVIDER, PROVIDER, &OBJECT), (PROVIDER, IID_2026, &OBJECT)];

// The public API's error codes.
pub const INVALID_CONTAINER_NAME: HRESULT = 0x8083_0001_u32 as i32;
pub const NO_ACCESS: HRESULT = 0x8083_0002_u32 as i32;
pub const OUT_OF_LOCAL_STORAGE: HRESULT = 0x8083_0003_u32 as i32;
pub const UPDATE_TOO_BIG: HRESULT = 0x8083_0005_u32 as i32;
pub const QUOTA_EXCEEDED: HRESULT = 0x8083_0006_u32 as i32;
pub const BUFFER_TOO_SMALL: HRESULT = 0x8083_0007_u32 as i32;
pub const BLOB_NOT_FOUND: HRESULT = 0x8083_0008_u32 as i32;

/// Per user and title, as documented.
const QUOTA: u64 = 256 << 20;
/// What one update may write in all, as documented.
const MAX_UPDATE: usize = 16 << 20;
const MANIFEST: &str = "manifest";
/// The number of blob names in the version's manifest (u32 LE). Not a
/// number, so no blob file can have this name.
const BLOB_COUNT: &str = "blobs";
/// The [`fnv1a`] of the version's manifest bytes (u64 LE), for a manifest
/// that kept its length but not its bytes (an end overwritten with zeros
/// parses with the same count). Not a number either.
const MANIFEST_HASH: &str = "hash";
/// Readable part of a container's folder name, at most.
const READABLE: usize = 100;
/// After a version's name: the one before the newest, kept until the next save, and then which one took its place
/// ([`Version::id`]): the one before another PC's save is not the one before ours. No other build reads it or takes it for a
/// version of its own.
const OLD: &str = ".old-";

/// Every save operation, one at a time so none sees another's half-made
/// version, and in the order they were asked for: a save handed to a thread of
/// ours ([`submit_async`]) has its place before the title asks for anything
/// else, so what is read or saved after it finds it made.
static SAVES: Turns = Turns { state: Mutex::new(Order { next: 0, now: 0, over: BTreeSet::new() }), moved: Condvar::new() };

struct Turns {
    state: Mutex<Order>,
    moved: Condvar,
}

struct Order {
    /// The number of the next place asked for, and of the one whose turn it is.
    next: u64,
    now: u64,
    /// Places given up before their turn.
    over: BTreeSet<u64>,
}

/// A place in the order of [`Turns`], given up when it is dropped.
struct Place<'a> {
    turns: &'a Turns,
    number: u64,
}

impl Turns {
    fn order(&self) -> std::sync::MutexGuard<'_, Order> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ask(&self) -> Place<'_> {
        let mut order = self.order();
        order.next += 1;
        Place { turns: self, number: order.next - 1 }
    }

    /// Waits, `most` at most, for every place asked for by now to be given up; whether they were.
    fn settled(&self, most: std::time::Duration) -> bool {
        let order = self.order();
        let last = order.next;
        let (order, _) =
            self.moved.wait_timeout_while(order, most, |order| order.now < last).unwrap_or_else(|e| e.into_inner());
        order.now >= last
    }
}

/// Before the process ends: a save being written beside the title's threads ([`submit_from`]) is finished, or it would
/// be lost, the one before it kept. Three seconds at most, a slow disk's; at once when none is under way.
pub fn settle() {
    if !SAVES.settled(std::time::Duration::from_secs(3)) {
        tracing::warn!("game save: still being written after three seconds, the game ends without it");
    }
}

impl Place<'_> {
    /// Returns once every place asked for before this one is given up.
    fn wait(&self) {
        let mut order = self.turns.order();
        while order.now != self.number {
            order = self.turns.moved.wait(order).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut order = self.turns.order();
        order.over.insert(self.number);
        while order.over.first() == Some(&order.now) {
            order.over.pop_first();
            order.now += 1;
        }
        self.turns.moved.notify_all();
    }
}

fn saves_lock() -> Place<'static> {
    let place = SAVES.ask();
    place.wait();
    place
}

/// The turn of one operation on the saves `at` or above, among the title's threads and among the games open.
struct Turn {
    _alone: Alone,
    _place: Place<'static>,
}

fn turn(at: &Path) -> Turn {
    let place = saves_lock();
    Turn { _alone: Alone::with(at), _place: place }
}

/// Held by one game at a time for each `saves` folder: two can be open, and the one would take what the other is just
/// writing for a leftover.
struct Alone(*mut c_void);

/// How long another game's operation is waited for: one that stopped in the middle of its own does not stop this one,
/// which replaces nothing of the other's either way.
const OTHER_GAME: Duration = Duration::from_millis(250);

impl Alone {
    fn with(at: &Path) -> Alone {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let saves = saves_above(at).unwrap_or(at).to_string_lossy().to_lowercase();
        let name = format!("Local\\leonida saves {:016x}", fnv1a(saves.as_bytes()));
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: a name with its end, and no attributes.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Alone(handle);
        }
        // SAFETY: the handle just made.
        match unsafe { WaitForSingleObject(handle, OTHER_GAME.as_millis() as u32) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Alone(handle),
            _ => {
                tracing::warn!("game save: another game has these saves open and is busy with them, not waited for");
                // SAFETY: as above, and it is not used again.
                unsafe { CloseHandle(handle) };
                Alone(std::ptr::null_mut())
            }
        }
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: held since `with`, on this thread (the raw pointer keeps it there).
            unsafe {
                windows_sys::Win32::System::Threading::ReleaseMutex(self.0);
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

/// The `saves` folder that `dir` is in or is.
fn saves_above(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|at| at.file_name().is_some_and(|name| name.eq_ignore_ascii_case("saves")))
}

/// Copies every save of the title to the folder `to` (made if there is one) and gives how many
/// files; no save is written meanwhile, so the copy is one the title could load. For the
/// online session about to begin (`crate::online`).
pub(crate) fn copy_saves(to: &Path) -> std::io::Result<usize> {
    let from = runtime::title().saves();
    let _saves = turn(&from);
    if from.is_dir() { copy_dir(&from, to) } else { Ok(0) }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut files = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (at, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            files += copy_dir(&at, &to)?;
        } else {
            std::fs::copy(&at, &to)?;
            files += 1;
        }
    }
    Ok(files)
}

#[cfg(test)]
#[test]
fn the_saves_are_copied_whole() {
    let base = std::env::temp_dir().join(format!("leonida-copy-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (from, to) = (base.join("saves"), base.join("online").join("saves-x"));
    std::fs::create_dir_all(from.join("a").join("v1")).unwrap();
    std::fs::write(from.join("a").join("v1").join("0"), b"one").unwrap();
    std::fs::write(from.join("b"), b"two").unwrap();
    assert_eq!(copy_dir(&from, &to).unwrap(), 2);
    assert_eq!(std::fs::read(to.join("a").join("v1").join("0")).unwrap(), b"one");
    assert_eq!(std::fs::read(to.join("b")).unwrap(), b"two");
    assert!(from.join("b").is_file(), "the saves stay");
    std::fs::remove_dir_all(&base).unwrap();
}

/// `name` as a file name: letters, digits, `-` and `_` stay, every other
/// byte becomes `%XX`. The result never contains a dot.
fn file_name(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The name behind a file name from [`file_name`]; `None` for other files.
fn decode(file: &str) -> Option<String> {
    if file.contains('.') {
        return None;
    }
    let mut out = Vec::new();
    let mut bytes = file.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

/// 64-bit FNV-1a, stable across builds.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// The container's folder: its name made safe, cut short, then `~` and a
/// hash of the exact name ([`fnv1a`]).
fn container_dir(root: &Path, name: &str) -> PathBuf {
    let hash = fnv1a(name.as_bytes());
    let mut readable = file_name(name);
    readable.truncate(READABLE); // ASCII only
    root.join(format!("{readable}~{hash:016x}"))
}

/// Documented: the path part (up to the last `/`) letters, digits, `_` and
/// `/`; the file part letters, digits, `_`, `.` and `-`, not empty, not
/// ending in `.`, no `..`; 256 characters at most.
fn valid_container(name: &str) -> bool {
    let (path, file) = name.rsplit_once('/').unwrap_or(("", name));
    name.len() <= 256
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'/')
        && !file.is_empty()
        && !file.ends_with('.')
        && !file.contains("..")
        && file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// A committed version of a container.
#[derive(Clone, Debug, Default)]
struct Version {
    dir: PathBuf,
    number: u64,
    /// Which one took its place, where it is the one before the newest ([`OLD`]).
    next: Option<u64>,
    /// Its files as they were read, without what others put beside them.
    files: Files,
    /// What tells it from any other, in the name of the one before it: its number, and when its manifest was written.
    id: u64,
    name: String,
    display: String,
    /// Blob names with their sizes; blob `i` is the file `i`.
    blobs: Vec<(String, u64)>,
    /// The blobs that were read from it or written to it, by name. (All that the title has of its saves is a few hundred
    /// kilobytes, and never more than its quota.)
    data: BTreeMap<String, Arc<Vec<u8>>>,
}

/// The files of a version's folder, each with its size and when it was written: no two versions of one number have the same.
type Files = BTreeMap<OsString, (u64, u64)>;

/// The size of what is no file.
const NO_FILE: u64 = u64::MAX;

/// All that is in the folder `dir`. What was listed and is gone as it is asked for (a program that synchronises folders makes
/// files for a moment) is not there, and what others put there never keeps a save from being read.
fn files_in(dir: &Path) -> std::io::Result<Files> {
    let file = |file: std::io::Result<std::fs::DirEntry>| {
        let file = match file {
            Ok(file) => file,
            Err(e) => return Some(Err(e)),
        };
        // (Asked of the file: what the folder has of one with a second name may be out of date.)
        let seen = match std::fs::metadata(file.path()) {
            Ok(m) => seen(&m),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) if !is_our_name(&file.file_name()) => (NO_FILE, 0),
            Err(e) => return Some(Err(e)),
        };
        Some(Ok((file.file_name(), seen)))
    };
    let files = std::fs::read_dir(dir).and_then(|files| files.filter_map(file).collect());
    files.map_err(at("list", dir))
}

/// The size of a file and when it was written.
fn seen(m: &std::fs::Metadata) -> (u64, u64) {
    use std::os::windows::fs::MetadataExt as _;
    (if m.is_file() { m.len() } else { NO_FILE }, m.last_write_time())
}

/// What a file holds, and its [`seen`] as it does. An error while any program has it open to write into it: neither its size
/// nor its date says so before that one is done, and none may begin as it is read.
fn read_still(file: &Path) -> std::io::Result<(Vec<u8>, (u64, u64))> {
    use std::io::Read as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
    let mut open = std::fs::File::options().read(true).share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE).open(file)?;
    let (mut data, seen) = (Vec::new(), seen(&open.metadata()?));
    open.read_to_end(&mut data)?;
    Ok((data, seen))
}

/// `e`, of something that was there and is read again: that it is gone now is no answer that there is nothing.
fn went(e: std::io::Error) -> std::io::Error {
    if e.kind() == std::io::ErrorKind::NotFound { std::io::Error::other(format!("it went as it was read: {e}")) } else { e }
}

/// `dir` was written into as it was read: what was read of it may be of two saves.
fn changed(dir: &Path) -> std::io::Error {
    std::io::Error::other(format!("{} was written into as it was read", dir.display()))
}

/// Whether a version has a file of this name.
fn is_our_name(file: &std::ffi::OsStr) -> bool {
    let is_ours = |file: &str| [MANIFEST, MANIFEST_HASH, BLOB_COUNT].contains(&file) || file.bytes().all(|b| b.is_ascii_digit());
    file.to_str().is_some_and(is_ours)
}

/// Whether all of a version's `files` were written here: a program that synchronises folders puts the save of another PC
/// beside ours, under a name of its own.
fn are_ours_alone(files: &Files) -> bool {
    files.iter().all(|(file, (size, _))| *size != NO_FILE && is_our_name(file))
}

/// [`files_in`] without what others put there.
fn our_files_in(dir: &Path) -> std::io::Result<Files> {
    let mut files = files_in(dir)?;
    files.retain(|file, (size, _)| *size != NO_FILE && is_our_name(file));
    Ok(files)
}

/// Whether nothing is in `now` that was not in `then`, as it was.
fn holds_no_more(now: &Files, then: &Files) -> bool {
    now.iter().all(|(file, seen)| then.get(file) == Some(seen))
}

impl Version {
    fn blob(&self, i: usize) -> PathBuf {
        self.dir.join(i.to_string())
    }

    fn size(&self) -> u64 {
        self.blobs.iter().map(|(_, size)| size).sum()
    }

    /// Whether it is `other`: its files are as they were, or its blobs are the same byte for byte where both have them (who
    /// restores a folder gives other dates).
    fn is(&self, other: &Version) -> bool {
        let is_same = |(name, _): &(String, u64)| self.data.get(name).is_some_and(|data| other.data.get(name) == Some(data));
        let is_like = self.number == other.number && self.blobs == other.blobs;
        is_like && (self.files == other.files || self.blobs.iter().all(is_same))
    }

    /// Reads the blobs `names` that it has into [`Version::data`]: as they were when its files were listed, or an error.
    fn read(&mut self, names: &[String]) -> std::io::Result<()> {
        for name in names {
            let Some(i) = self.blobs.iter().position(|(blob, _)| blob == name) else { continue };
            let file = self.blob(i);
            let (data, seen) = read_still(&file).map_err(|e| went(at("read", &file)(e)))?;
            if self.files.get(&OsString::from(i.to_string())) != Some(&seen) {
                return Err(changed(&self.dir));
            }
            self.data.insert(name.clone(), Arc::new(data));
        }
        if our_files_in(&self.dir).map_err(went)? == self.files { Ok(()) } else { Err(changed(&self.dir)) }
    }
}

/// [`Version::id`].
fn id_of(number: u64, files: &Files) -> u64 {
    let written = files.get(std::ffi::OsStr::new(MANIFEST)).map_or(0, |(_, written)| *written);
    fnv1a(&[number, written].map(u64::to_le_bytes).concat())
}

/// The manifest: length-prefixed strings (u32 LE): container name, display
/// name, then each blob name.
fn manifest(name: &str, display: &str, blobs: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in [name, display].into_iter().chain(blobs.iter().copied()) {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

fn parse_manifest(bytes: &[u8]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (len, tail) = rest.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        out.push(String::from_utf8(tail.get(..len)?.to_vec()).ok()?);
        rest = &tail[len..];
    }
    (out.len() >= 2).then_some(out)
}

fn version_number(name: &str) -> Option<u64> {
    let digits = name.strip_prefix('v')?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The number in the name of a version's folder; and which one took its place, in that of the one before the newest ([`OLD`]).
fn version_name(file: &str) -> Option<(u64, Option<u64>)> {
    let Some((version, next)) = file.split_once(OLD) else { return Some((version_number(file)?, None)) };
    let is_mark = next.len() == 16 && next.bytes().all(|b| b.is_ascii_hexdigit());
    Some((version_number(version)?, Some(u64::from_str_radix(next, 16).ok().filter(|_| is_mark)?)))
}

/// Torn versions already reported at warn level: `current` runs several
/// times per save operation and would repeat it each time.
static TORN_REPORTED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Whether `version` is reported torn for the first time.
fn first_torn_report(version: &Path) -> bool {
    let mut seen = TORN_REPORTED.lock().unwrap_or_else(|e| e.into_inner());
    if seen.iter().any(|p| p == version) {
        return false;
    }
    seen.push(version.to_owned());
    true
}

/// Logs a skipped torn version: once per path at warn, then at debug.
fn torn(version: &Path, why: &str) {
    if first_torn_report(version) {
        tracing::warn!(version = %version.display(), why, "game save: torn version skipped");
    } else {
        tracing::debug!(version = %version.display(), why, "game save: torn version skipped");
    }
}

/// What lies in a container's folder.
#[derive(Default)]
struct Found {
    /// The versions, the newest first, and after them those kept as the one before ([`OLD`]).
    versions: Vec<Entry>,
    /// The highest number there is, a version's or anything else's.
    highest: u64,
    /// What a save that did not end was writing.
    leftovers: Vec<PathBuf>,
    /// Something is there that is none of this file's: a player's own copy, another PC's version under another name.
    has_more: bool,
}

#[derive(Clone, Debug)]
struct Entry {
    dir: PathBuf,
    number: u64,
    /// As [`Version::next`].
    next: Option<u64>,
}

impl Entry {
    /// Removes the version, which was seen to hold `files`. It gets a name first that is nobody's: what came into it since is
    /// seen then, nothing more comes, and it stays if there is any (as it does where another program holds it). Gives where
    /// it is where it could not be removed.
    fn remove(&self, files: &Files) -> Result<(), PathBuf> {
        let going = self.dir.with_file_name(format!("v{}{OLD}{:016x}", self.number, 0));
        if self.dir != going {
            std::fs::rename(&self.dir, &going).map_err(|_| self.dir.clone())?;
        }
        let now = files_in(&going).ok().filter(|now| holds_no_more(now, files)).ok_or_else(|| going.clone())?;
        let removed = now.keys().try_for_each(|file| std::fs::remove_file(going.join(file)));
        removed.and_then(|()| std::fs::remove_dir(&going)).map_err(|_| going)
    }

    /// Moves the version to the folder `to`, as a plain one. One that another program holds has its files there again; they
    /// are given, as its folder is there still, and may go as long as it holds nothing else.
    fn move_into(&self, to: &Path) -> std::io::Result<Option<Files>> {
        let plain = to.join(format!("v{}", self.number));
        let to = if taken(&plain) { to.join(self.dir.file_name().unwrap_or_default()) } else { plain };
        match std::fs::rename(&self.dir, &to) {
            Err(e) if is_held(&e) => {
                let files = files_in(&self.dir)?;
                name_again(&self.dir, &to, files.keys().map(OsString::as_os_str), false)?;
                if files_in(&self.dir).is_ok_and(|now| now == files) {
                    return Ok(Some(files));
                }
                let _ = std::fs::remove_dir_all(&to);
                Err(changed(&self.dir))
            }
            done => done.map_err(at("set aside", &self.dir)).map(|()| None),
        }
    }
}

/// What a version's folder holds.
enum Holds {
    Whole(Version),
    /// One that is damaged, or that is just being put there.
    Torn,
    /// A whole version of another container than the one whose folder it is in.
    Stray,
    /// One that is whole and written in a way this build does not know.
    Unknown,
}

fn find(dir: &Path) -> std::io::Result<Found> {
    let mut found = Found::default();
    for entry in std::fs::read_dir(dir).map_err(at("list", dir))? {
        let entry = entry.map_err(at("list", dir))?;
        let file = entry.file_name();
        let file = file.to_string_lossy();
        if let Some((number, next)) = version_name(&file) {
            found.highest = found.highest.max(number);
            found.versions.push(Entry { dir: entry.path(), number, next });
        } else if file.strip_suffix(".new").and_then(version_number).is_some() {
            found.leftovers.push(entry.path());
        } else {
            found.has_more = true;
        }
    }
    found.versions.sort_unstable_by_key(|v| (v.next.is_some(), std::cmp::Reverse(v.number)));
    Ok(found)
}

/// What the version folder `of` in the container's folder `dir` holds; an error where the host does not say now.
fn holds(dir: &Path, of: &Entry) -> std::io::Result<Holds> {
    let path = &of.dir;
    let read = |file: &str| match read_still(&path.join(file)) {
        Ok(read) => Ok(Some(read)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at("read", &path.join(file))(e)),
    };
    let Some((manifest, of_manifest)) = read(MANIFEST)? else {
        // (A folder that goes as it is read is no damaged version, for which an older one is shown: it is looked at again.)
        return if taken(path) { Ok(Holds::Torn) } else { Err(changed(path)) };
    };
    // A manifest whose end was overwritten (zeros) keeps its length and
    // often its count; the hash of its bytes, staged in the same `.new`
    // directory and committed by the same rename, tells. None: a version
    // written before the hash.
    let hash = read(MANIFEST_HASH)?.map(|(hash, _)| hash);
    let is_hashed = hash.as_deref() == Some(&fnv1a(&manifest).to_le_bytes()[..]);
    let Some(mut names) = parse_manifest(&manifest) else {
        return Ok(if is_hashed { Holds::Unknown } else { Holds::Torn });
    };
    let blobs = names.split_off(2);
    let Ok([name, display]) = <[String; 2]>::try_from(names) else { return Ok(Holds::Torn) };
    // A manifest cut at a string boundary parses with fewer blob names
    // whose files are here; the count, written before it, tells. None:
    // a version written before the count.
    if read(BLOB_COUNT)?.is_some_and(|(count, _)| count != (blobs.len() as u32).to_le_bytes()) {
        torn(path, "blob count does not match its manifest");
        return Ok(Holds::Torn);
    }
    if hash.is_some() && !is_hashed {
        torn(path, "manifest hash does not match its bytes");
        return Ok(Holds::Torn);
    }
    let expected = container_dir(Path::new(""), &name);
    if !dir.file_name().zip(expected.file_name()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)) {
        return Ok(Holds::Stray);
    }
    // (After the manifest, which who fills the folder may bring last; and that one is still the one that was read.)
    let files = our_files_in(path).map_err(went)?;
    if files.get(std::ffi::OsStr::new(MANIFEST)) != Some(&of_manifest) {
        return Err(changed(path));
    }
    let size = |i: usize| files.get(&OsString::from(i.to_string())).map(|(size, _)| *size);
    let blobs = blobs.into_iter().enumerate().map(|(i, blob)| Some((blob, size(i)?))).collect::<Option<Vec<_>>>();
    let Some(blobs) = blobs else { return Ok(Holds::Torn) };
    let (number, id) = (of.number, id_of(of.number, &files));
    Ok(Holds::Whole(Version { dir: path.clone(), number, next: of.next, files, id, name, display, blobs, data: BTreeMap::new() }))
}

/// The version of the container `dir`: the newest that is whole, the one before it where it is damaged (VIctory's recovery
/// rule: a broken newer directory keeps its number, not its priority). An error where a newer one cannot be read now or is
/// another build's: what is older is not shown in its place.
fn current(dir: &Path) -> std::io::Result<Option<Version>> {
    newest(dir, &find(dir)?)
}

fn newest(dir: &Path, found: &Found) -> std::io::Result<Option<Version>> {
    let mut is_damaged = false;
    for entry in &found.versions {
        match holds(dir, entry)? {
            Holds::Whole(version) => {
                if entry.next.is_some() {
                    tracing::warn!(version = %entry.dir.display(), "game save: the newest is damaged, the one before it is used");
                }
                return Ok(Some(version));
            }
            Holds::Unknown => return Err(NoneIsWhole { is_unknown: true }.into()),
            Holds::Torn => is_damaged = true,
            // (Nothing is wrong with it: a player's copy of a folder, under another name, is no container.)
            Holds::Stray => {}
        }
    }
    if is_damaged { Err(NoneIsWhole { is_unknown: false }.into()) } else { Ok(None) }
}

/// What [`current`] says of a container that has versions, and none that it can read.
#[derive(Clone, Copy, Debug)]
struct NoneIsWhole {
    /// The newest is whole, and written in a way this build does not know.
    is_unknown: bool,
}

impl std::fmt::Display for NoneIsWhole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_unknown {
            "its newest save version is whole and not one this build can read: another build's, which it is left to"
        } else {
            "no complete committed save version"
        })
    }
}

impl std::error::Error for NoneIsWhole {}

impl From<NoneIsWhole> for std::io::Error {
    fn from(none: NoneIsWhole) -> Self {
        std::io::Error::new(std::io::ErrorKind::InvalidData, none)
    }
}

impl NoneIsWhole {
    /// Whether `e` says so, and nothing there is another build's.
    fn is_all_damaged(e: &std::io::Error) -> bool {
        Self::of(e).is_some_and(|none| !none.is_unknown)
    }

    fn is_another_builds(e: &std::io::Error) -> bool {
        Self::of(e).is_some_and(|none| none.is_unknown)
    }

    fn of(e: &std::io::Error) -> Option<Self> {
        e.get_ref()?.downcast_ref::<Self>().copied()
    }
}

/// Beside the title's `saves`: what of them was in the way of a new save and not the title's own to replace, each container
/// as it was. Nothing is ever deleted there, and no build reads it.
const ASIDE: &str = "saves-set-aside";

/// A free name in [`ASIDE`] for the container `dir`, or for some of its versions: put back without the number at its end,
/// the folder is the container again.
fn name_aside(dir: &Path) -> std::io::Result<PathBuf> {
    let (Some(saves), Some(name)) = (saves_above(dir), dir.file_name()) else {
        return Err(std::io::Error::other(format!("no place to set {} aside", dir.display())));
    };
    let folder = saves.with_file_name(ASIDE);
    std::fs::create_dir_all(&folder).map_err(at("create", &folder))?;
    let mut names = (0..=u16::MAX).map(|n| folder.join(format!("{}.{n}", name.to_string_lossy())));
    names.find(|to| !taken(to)).ok_or_else(|| exhausted(format_args!("set {} aside", dir.display()), None))
}

/// Takes the folder `dir` out of the `saves` as it is; `why`, for the log.
fn set_aside(dir: &Path, why: &str) -> std::io::Result<()> {
    let to = name_aside(dir)?;
    rename_in_time(dir, &to, TITLES_PATIENCE, |from, to| std::fs::rename(from, to)).map_err(at("set aside", dir))?;
    tracing::error!(from = %dir.display(), to = %to.display(), why, "game save: a save is kept there as it is");
    tell_aside(&to);
    Ok(())
}

/// The player is told of a save that is kept as it is, in the folder `at`, and that a new one is made.
fn tell_aside(at: &Path) {
    #[cfg(not(test))]
    leonida_gpu::disk::of_a_save("notice.save.aside", at);
    #[cfg(test)]
    TOLD_ASIDE.with_borrow_mut(|told| told.push(at.to_owned()));
}

// What the player was told on this thread of saves that are kept.
#[cfg(test)]
thread_local! {
    static TOLD_ASIDE: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The version of container `name` in `dir`; none for a missing container
/// or another name that hashes alike.
fn current_named(dir: &Path, name: &str) -> std::io::Result<Option<Version>> {
    match current(dir) {
        Ok(v) => Ok(v.filter(|v| v.name == name)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// A blob of a new version.
enum Source<'a> {
    Data(&'a [u8]),
}

/// Whether `path` names something, or something the host will not show
/// (being deleted, refused): only a name known to be free is free.
fn taken(path: &Path) -> bool {
    !matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Numbers past a taken one that a commit tries before it gives up.
const COMMIT_TRIES: u64 = 64;

/// Why a name a commit or a delete wants cannot be used.
enum InTheWay {
    /// Something is there (path and what is on disk).
    Taken(String),
    /// A real error: what is there could not be removed, or the host would
    /// not say whether anything is there.
    Failed(std::io::Error),
}

/// `path` as a version to commit to: free, or in the way. A version already
/// there is never replaced.
fn free_version(path: &Path) -> Result<(), InTheWay> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(InTheWay::Taken(format!("{} ({} there)", path.display(), on_disk(path)))),
        Err(e) => Err(InTheWay::Failed(at("inspect", path)(e))),
    }
}

/// `path`, a leftover name (staging, removed container), made free: it was,
/// or what was there is removed now.
fn clear_leftover(path: &Path) -> Result<(), InTheWay> {
    if !taken(path) {
        return Ok(());
    }
    std::fs::remove_dir_all(path).map_err(|e| InTheWay::Failed(at("remove leftover", path)(e)))
}

impl std::fmt::Display for InTheWay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InTheWay::Taken(what) => write!(f, "taken: {what}"),
            InTheWay::Failed(e) => write!(f, "{e}"),
        }
    }
}

/// Whether a rename's error says the target name is taken.
fn name_taken(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::DirectoryNotEmpty)
}

/// The error of a search for a free name that ran out of tries: of the kind
/// of the last real error met on the way, with its message, or "already
/// exists" when every name was simply taken.
fn exhausted(what: std::fmt::Arguments<'_>, real: Option<std::io::Error>) -> std::io::Error {
    match real {
        Some(e) => std::io::Error::new(e.kind(), format!("{what}; last error: {e}")),
        None => std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{what}: every name is taken")),
    }
}

/// `e` with the step and the path it failed on, of the same kind, so the log
/// of a failed save says which operation the host refused. The message is
/// only formatted when there is an error.
fn at<'a>(step: &'a str, path: &'a Path) -> impl FnOnce(std::io::Error) -> std::io::Error + 'a {
    move |e| wrap(e, format_args!("{step} {}", path.display()), path)
}

/// `e` of the same kind, said of `what`. For "already exists" it adds what
/// is on disk at `target` (file, folder or other): the datum a log of
/// os error 183 lacked.
fn wrap(e: std::io::Error, what: std::fmt::Arguments<'_>, target: &Path) -> std::io::Error {
    if e.kind() == std::io::ErrorKind::AlreadyExists {
        let found = on_disk(target);
        std::io::Error::new(e.kind(), format!("{what} ({found} there): {e}"))
    } else {
        std::io::Error::new(e.kind(), format!("{what}: {e}"))
    }
}

/// What is on disk at `path`, as a log reads it.
fn on_disk(path: &Path) -> String {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => "a file".to_owned(),
        Ok(m) if m.is_dir() => "a folder".to_owned(),
        Ok(_) => "a link or other entry".to_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "nothing".to_owned(),
        Err(e) => format!("an entry that cannot be read ({e})"),
    }
}

/// Writes the container's next version in `dir` and commits it, numbered
/// `number` or, when that number is in the way, the first free one above
/// it. A `v<N>` already there (a version `current` skipped or could not
/// see) is never replaced or reused, and a `v<N>.new` an earlier save left
/// that cannot be removed (a file in it held open, or a file of that name)
/// is stepped over. Before, the rename onto a non-empty `v<N>` failed
/// (ERROR_DIR_NOT_EMPTY) and a stuck `v<N>.new` failed the staging, for
/// that save and every later one. A failed commit removes what it staged.
#[cfg(test)]
fn commit(
    dir: &Path,
    number: u64,
    name: &str,
    display: &str,
    blobs: &[(&str, Source<'_>)],
) -> std::io::Result<()> {
    commit_with(dir, number, name, display, blobs, |from, to| std::fs::rename(from, to))
}

/// How long the title's own thread waits, as it saves or deletes, for what another program holds: it may be drawing the game.
const TITLES_PATIENCE: Duration = Duration::from_millis(40);

/// How long a thread of ours ([`submit_from`]) looks again at a save that cannot be read before a new one is made without it.
const PATIENCE: Duration = Duration::from_millis(500);

/// Whether the host refused because another program has a file open: access denied, a sharing violation, a lock violation.
fn is_held(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

/// Renames `from`, asked for again for as long as `patience` while something holds it. Not where the new name is taken: that
/// does not pass.
fn rename_in_time(
    from: &Path,
    to: &Path,
    patience: Duration,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let began = Instant::now();
    let (mut tries, mut pause) = (1_u32, Duration::from_millis(5));
    loop {
        let refused = match rename(from, to) {
            Ok(()) => break,
            Err(e) => e,
        };
        let left = patience.saturating_sub(began.elapsed());
        if left.is_zero() || !is_held(&refused) || taken(to) {
            if tries > 1 {
                let ms = began.elapsed().as_millis();
                tracing::warn!(file = %from.display(), tries, ms, "game save: another program holds it still, given up");
            }
            return Err(refused);
        }
        std::thread::sleep(pause.min(left));
        (tries, pause) = (tries + 1, (pause * 2).min(Duration::from_millis(80)));
    }
    if tries > 1 {
        let ms = began.elapsed().as_millis();
        tracing::info!(to = %to.display(), tries, ms, "game save: another program held it for a moment");
    }
    Ok(())
}

/// [`make`], for the tests that need no more of it.
#[cfg(test)]
fn commit_with(
    dir: &Path,
    number: u64,
    name: &str,
    display: &str,
    blobs: &[(&str, Source<'_>)],
    rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    make(dir, number, name, display, blobs, rename).map(drop)
}

/// [`commit`], with the rename that commits the staged version given, so a
/// test can put something in the target's way between the scan and the
/// rename. Gives the version made.
fn make(
    dir: &Path,
    number: u64,
    name: &str,
    display: &str,
    blobs: &[(&str, Source<'_>)],
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<Version> {
    let version = |n: u64| dir.join(format!("v{n}"));
    let staging = |n: u64| dir.join(format!("v{n}.new"));
    let first = number;
    let last = first.saturating_add(COMMIT_TRIES);
    let none_free = |real: Option<std::io::Error>| {
        exhausted(format_args!("no free save version number in v{first}..=v{last} in {}", dir.display()), real)
    };
    // The last real error met, kept for the message if every number fails.
    let mut real = None;
    // Each number skipped is logged with its own cause as it is skipped,
    // whether or not the save then succeeds.
    let skipped = |n: u64, why: &dyn std::fmt::Display| {
        tracing::warn!(
            dir = %dir.display(),
            wanted = first,
            skipped = n,
            reason = %why,
            "game save: version number in the way, skipped"
        );
    };
    let mut number = first;
    // A leftover staging folder is cleared when it can be; one that cannot
    // makes its number unusable.
    loop {
        match free_version(&version(number)).and_then(|()| clear_leftover(&staging(number))) {
            Ok(()) => break,
            Err(why) => {
                skipped(number, &why);
                if let InTheWay::Failed(e) = why {
                    real = Some(e);
                }
            }
        }
        if number == last {
            return Err(none_free(real));
        }
        number += 1;
    }
    let staged = staging(number);
    let result = match stage(&staged, name, display, blobs) {
        Err(e) => Err(e),
        Ok(files) => loop {
            let target = version(number);
            // Checked again before each rename: after a skip, the next number
            // was only free at the scan, and a version that appeared since,
            // even an empty folder (which a rename may replace), is stepped
            // over like one the rename meets.
            let why = match free_version(&target) {
                Err(why) => why,
                Ok(()) => {
                    let e = match rename(&staged, &target) {
                        Ok(()) => break is_as_staged(&target, &files),
                        // Held by another program, an antivirus before all: not waited for.
                        Err(e) if is_held(&e) && free_version(&target).is_ok() => {
                            break publish(&staged, &target, &files).and_then(|()| is_as_staged(&target, &files));
                        }
                        Err(e) => at("commit", &target)(e),
                    };
                    // An error that says the name is taken moves on, and so
                    // does any other while the target is in the way: an entry
                    // pending deletion is refused (access denied, not a
                    // folder) rather than reported as there. Any other error
                    // fails the save.
                    if !name_taken(&e) && free_version(&target).is_ok() {
                        break Err(e);
                    }
                    InTheWay::Failed(e)
                }
            };
            // The last error met is the one returned if no number is left.
            if number == last {
                let last_error = match why {
                    InTheWay::Failed(e) => Some(e),
                    InTheWay::Taken(_) => real.take(),
                };
                break Err(none_free(last_error));
            }
            skipped(number, &why);
            if let InTheWay::Failed(e) = why {
                real = Some(e);
            }
            number += 1;
        },
    };
    // (There still unless it was renamed. What another program holds of it goes with a later save.)
    let _ = std::fs::remove_dir_all(&staged);
    result?;
    tracing::debug!(container = name, version = number, "game save: committed");
    // (It is made, whether the host says what is there or not: it is known again by its blobs then.)
    let dir = version(number);
    let files = told::again_until(Instant::now() + TITLES_PATIENCE, || our_files_in(&dir)).unwrap_or_default();
    let data = blobs.iter().map(|(name, Source::Data(data))| ((*name).to_owned(), Arc::new(data.to_vec()))).collect();
    let blobs = blobs.iter().map(|(name, Source::Data(data))| ((*name).to_owned(), data.len() as u64)).collect();
    let id = id_of(number, &files);
    Ok(Version { dir, number, next: None, files, id, name: name.into(), display: display.into(), blobs, data })
}

/// Gives the version its place without the rename of its folder, which Windows refuses while any program has a file in it
/// open, however it shares it. What looks at new files (an antivirus, an index, a program that copies them) does so right
/// after they are written, and the save was lost for that. The files are on the disk already: each gets a second name in the
/// folder `target`, held or not, the manifest last. Until that one is there, no build takes the folder for a version.
fn publish(staged: &Path, target: &Path, files: &[(String, u64)]) -> std::io::Result<()> {
    let began = Instant::now();
    name_again(staged, target, files.iter().map(|(file, _)| file.as_ref()), true)?;
    let ms = format_args!("{:.1}", began.elapsed().as_secs_f64() * 1e3);
    tracing::info!(to = %target.display(), ms, "game save: another program holds the new save's files, it is made all the same");
    Ok(())
}

/// Makes the folder `target` with the `files` of `from` in it, in that order, whoever holds them. Each has a second name
/// there where `is_same_file`, or a copy if the drive has none (exFAT). Else it is a copy, which nobody changes by writing
/// into `from`, and has a second name only if another program does not let it be read.
fn name_again<'a>(
    from: &Path,
    target: &Path,
    mut files: impl Iterator<Item = &'a std::ffi::OsStr>,
    is_same_file: bool,
) -> std::io::Result<()> {
    std::fs::create_dir(target).map_err(at("create", target))?;
    let place = |file: &std::ffi::OsStr| {
        let (from, to) = (from.join(file), target.join(file));
        let name = || std::fs::hard_link(&from, &to);
        let copy = || {
            if from.is_dir() {
                return copy_dir(&from, &to).map(drop);
            }
            std::fs::copy(&from, &to)?;
            std::fs::File::options().write(true).open(&to)?.sync_all()
        };
        let placed = if is_same_file {
            name().or_else(|_| copy())
        } else {
            copy().or_else(|_| {
                let _ = std::fs::remove_file(&to);
                name()
            })
        };
        placed.map_err(at("place", &to))
    };
    let placed = files.try_for_each(place);
    if placed.is_err() {
        let _ = std::fs::remove_dir_all(target);
    }
    placed
}

/// Whether a version just committed has every one of its files, as long as they were written. Whoever held one of them, and
/// was waited for, may have taken it away: the version before was deleted for one that could not be read. One that is not
/// whole does not stay, and its error is the antivirus' to be told of.
fn is_as_staged(version: &Path, files: &[(String, u64)]) -> std::io::Result<()> {
    let length = |file: &str| std::fs::metadata(version.join(file)).ok().filter(std::fs::Metadata::is_file).map(|m| m.len());
    let Some((file, _)) = files.iter().find(|(file, len)| length(file) != Some(*len)) else { return Ok(()) };
    // (Without that one it is no version, wherever the rest of it stays.)
    let _ = std::fs::remove_file(version.join(MANIFEST));
    let leftover = version.with_extension("new");
    let going = if std::fs::rename(version, &leftover).is_ok() { &leftover } else { version };
    let _ = std::fs::remove_dir_all(going);
    let what = format!("{} was taken away or cut short as soon as it was written", version.join(file).display());
    Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, what))
}

/// Writes a complete version into `staged` (a name free now), flushed to
/// disk; its files with their lengths.
fn stage(staged: &Path, name: &str, display: &str, blobs: &[(&str, Source<'_>)]) -> std::io::Result<Vec<(String, u64)>> {
    // Two steps, so a failure says whether the container folder or the
    // staging folder was refused.
    if let Some(container) = staged.parent() {
        std::fs::create_dir_all(container).map_err(at("create container folder", container))?;
    }
    std::fs::create_dir(staged).map_err(at("create staging folder", staged))?;
    let write = |path: PathBuf, data: &[u8]| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&path).map_err(at("create", &path))?;
        file.write_all(data).map_err(at("write", &path))?;
        file.sync_all().map_err(at("flush", &path))
    };
    let mut files = Vec::new();
    for (i, (_, Source::Data(data))) in blobs.iter().enumerate() {
        write(staged.join(i.to_string()), data)?;
        files.push((i.to_string(), data.len() as u64));
    }
    let names: Vec<&str> = blobs.iter().map(|(n, _)| *n).collect();
    let manifest = manifest(name, display, &names);
    let (count, hash) = ((names.len() as u32).to_le_bytes(), fnv1a(&manifest).to_le_bytes());
    for (file, data) in [(BLOB_COUNT, &count[..]), (MANIFEST_HASH, &hash[..]), (MANIFEST, &manifest[..])] {
        write(staged.join(file), data)?;
        files.push((file.to_owned(), data.len() as u64));
    }
    Ok(files)
}

/// The containers under a provider's root, by exact name; containers in
/// the old one-file-per-blob layout are converted first.
fn containers(root: &Path) -> Vec<(String, PathBuf)> {
    let all = containers_told(root, Duration::ZERO, &mut |_, _| {});
    all.into_iter().map(|(name, _)| (name.clone(), container_dir(root, &name))).collect()
}

/// [`containers`] with the version of each, those that cannot be read looked at again for as long as `patience` in all, and
/// then given to `unread` with what the host says: it is there, whatever the title takes from its not being in the list.
fn containers_told(
    root: &Path,
    patience: Duration,
    unread: &mut dyn FnMut(&Path, &std::io::Error),
) -> Vec<(String, Version)> {
    let until = Instant::now() + patience;
    let entries = match Told::look_again(root, until, || std::fs::read_dir(root)?.collect::<std::io::Result<Vec<_>>>()) {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                unread(root, &e);
            }
            return Vec::new();
        }
    };
    let mut left: Vec<PathBuf> = entries.iter().map(std::fs::DirEntry::path).filter(|path| path.is_dir()).collect();
    for gone in left.extract_if(.., |path| path.extension().is_some_and(|e| e == "gone")) {
        let _ = std::fs::remove_dir_all(gone);
    }
    let mut out: Vec<(String, Version)> = Vec::new();
    loop {
        let mut refused = Vec::new();
        for path in left {
            match in_folder(root, &path) {
                Ok(found) => {
                    out.extend(found.map(|v| (v.name.clone(), v)));
                    Told::now().could_read(&path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => refused.push((path, e)),
            }
        }
        let is_waited_for = Instant::now() < until && refused.iter().any(|(path, _)| !Told::now().has_waited(path));
        if !is_waited_for {
            for (path, e) in refused {
                if !patience.is_zero() {
                    Told::now().wait_no_more(&path);
                }
                unread(&path, &e);
            }
            break;
        }
        std::thread::sleep(A_LITTLE);
        left = refused.into_iter().map(|(path, _)| path).collect();
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// The version of the container in the folder `path` of `root`, in either layout; none in a folder that is no container's.
fn in_folder(root: &Path, path: &Path) -> std::io::Result<Option<Version>> {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    if file.contains('~') {
        return current(path);
    }
    match decode(&file) {
        Some(name) => migrate(root, &name, path),
        None => Ok(None),
    }
}

/// The version of the one container `name`, in either layout; none where there is none.
fn container_now(root: &Path, name: &str) -> std::io::Result<Option<Version>> {
    let version = current_named(&container_dir(root, name), name);
    let old = root.join(file_name(name));
    let is_none = version.as_ref().map_or_else(NoneIsWhole::is_all_damaged, Option::is_none);
    if is_none && old.is_dir() { migrate(root, name, &old) } else { version }
}

/// Moves a container of the old layout (blob files named by encoded name,
/// a `.display` file) into a committed version, then removes it. Gives the
/// version the container has then; none where `old` is no container (a
/// folder of the player's, with copies of the saves in it).
fn migrate(root: &Path, name: &str, old: &Path) -> std::io::Result<Option<Version>> {
    let dir = container_dir(root, name);
    let refused = |e: std::io::Error| {
        tracing::warn!(container = name, %e, "game save: not moved to the versioned layout yet");
        e
    };
    let there = match current_named(&dir, name) {
        // (What is damaged there is no reason to leave this one unseen.)
        Err(e) if NoneIsWhole::is_all_damaged(&e) => None,
        there => there.map_err(refused)?,
    };
    // Every blob is read or nothing is moved: a blob left out here would
    // be deleted with the old folder below, now or at a later open. What
    // cannot be read now (another program holds it) stays where it is.
    let Some(first) = FirstLayout::read(old).map_err(refused)? else { return Ok(None) };
    let is_same = there.as_ref().is_none_or(|there| first.is_in(there));
    let version = match there {
        // There already: a crash after the commit, or another save, for which this one is not deleted.
        Some(version) => version,
        None => {
            let sources: Vec<_> = first.blobs.iter().map(|(n, d)| (n.as_str(), Source::Data(d))).collect();
            let number = find(&dir).map_or(0, |found| found.highest).saturating_add(1);
            let rename = |from: &Path, to: &Path| std::fs::rename(from, to);
            make(&dir, number, name, &first.display, &sources, rename).map_err(refused)?
        }
    };
    let gone = if is_same && !first.has_more && files_in(old).is_ok_and(|now| now == first.files) {
        std::fs::remove_dir_all(old).map_err(at("remove old layout", old))
    } else {
        set_aside(old, "a save of the first layout with more than the container of its name has")
    };
    match gone {
        Ok(()) => tracing::debug!(container = name, "game save: moved to the versioned layout"),
        Err(e) => tracing::warn!(container = name, %e, "game save: the old layout is left for a later open"),
    }
    Ok(Some(version))
}

/// A container of the old layout.
struct FirstLayout {
    display: String,
    /// By name.
    blobs: Vec<(String, Vec<u8>)>,
    /// Something is there that is not that layout's.
    has_more: bool,
    /// All that was there as it was read.
    files: Files,
}

impl FirstLayout {
    /// An error where a file cannot be read, or goes as it is: that is no answer that there is nothing.
    fn read(old: &Path) -> std::io::Result<Option<FirstLayout>> {
        let files = files_in(old).map_err(went)?;
        let display = old.join(".display");
        let display = match std::fs::read_to_string(&display) {
            Ok(display) => Some(display),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(at("read", &display)(e)),
        };
        let is_one = display.is_some();
        let (mut blobs, mut has_more) = (Vec::new(), false);
        for (file, (size, _)) in &files {
            match file.to_str().and_then(decode) {
                Some(blob) if *size != NO_FILE => {
                    let path = old.join(file);
                    blobs.push((blob, read_still(&path).map_err(|e| went(at("read", &path)(e)))?.0));
                }
                _ => has_more |= file != ".display",
            }
        }
        // (One that is written into meanwhile may be of two saves.)
        if files_in(old).map_err(went)? != files {
            return Err(changed(old));
        }
        blobs.sort();
        let read = FirstLayout { display: display.unwrap_or_default(), blobs, has_more, files };
        Ok((is_one || !read.blobs.is_empty()).then_some(read))
    }

    /// Whether `version` holds the same, byte for byte.
    fn is_in(&self, version: &Version) -> bool {
        let data = |i| std::fs::read(version.blob(i)).ok();
        let theirs = version.blobs.iter().enumerate().map(|(i, (name, _))| Some((name.clone(), data(i)?)));
        let mut theirs: Vec<_> = theirs.flatten().collect();
        theirs.sort();
        theirs == self.blobs
    }
}

/// What the containers under `root` hold, those of the old layout that could not be moved left out.
fn used_bytes(root: &Path) -> u64 {
    let containers = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path());
    let containers = containers.filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().contains('~')));
    containers.filter_map(|path| current(&path).ok().flatten()).map(|version| version.size()).sum()
}

/// Why a call on the save path fails: the code the title gets and what the
/// log says of it. A title that reports "save failed" gets no more than the
/// code, so each refusal is said where it is made ([`Refusal::said`]).
///
/// Not said, being answers a title asks for in normal use: BLOB_NOT_FOUND
/// (reading a save that does not exist yet), BUFFER_TOO_SMALL (asking for a
/// size), E_PENDING, and a call's own error read again as its result.
#[derive(Debug, PartialEq, Eq)]
struct Refusal {
    code: HRESULT,
    reason: String,
    /// The kind of the host's error, where it is one.
    host: Option<std::io::ErrorKind>,
}

impl Refusal {
    fn new(code: HRESULT, reason: impl Into<String>) -> Refusal {
        Refusal { code, reason: reason.into(), host: None }
    }

    /// A host error. `base`, the folder holding the save, reads `<saves>` in
    /// the reason: its path names the user of the host. Only so in these
    /// lines; the module's others (a version skipped, a save moved to the
    /// versioned layout) give whole paths.
    fn io(base: Option<&Path>, e: &std::io::Error) -> Refusal {
        let code = if e.kind() == std::io::ErrorKind::StorageFull {
            OUT_OF_LOCAL_STORAGE
        } else {
            NO_ACCESS
        };
        let mut reason = e.to_string();
        if let Some(base) = base.map(|b| b.display().to_string()).filter(|base| !base.is_empty()) {
            reason = reason.replace(&base, "<saves>");
        }
        Refusal { host: Some(e.kind()), ..Refusal::new(code, reason) }
    }

    /// Why the folder takes no save, for the player; `None` where it is not the folder's doing.
    fn to_tell(&self) -> Option<std::io::ErrorKind> {
        match self.code {
            OUT_OF_LOCAL_STORAGE => Some(std::io::ErrorKind::StorageFull),
            // (Not the host's word: the folder takes files, and no antivirus is to blame.)
            NO_ACCESS => Some(self.host.unwrap_or(std::io::ErrorKind::Other)),
            _ => None,
        }
    }

    /// The log's line. The container is empty when there is none.
    fn line(&self, call: &str, container: &str) -> String {
        let Refusal { code, reason, .. } = self;
        let name = code_name(*code);
        format!("game save: {call} failed: container {container:?}, {name} ({code:#010x}): {reason}")
    }

    /// Says it ([`log`]) and returns its code.
    fn said(self, call: &'static str, container: &str) -> HRESULT {
        let line = self.line(call, container);
        log(call, self.code, container, &line);
        #[cfg(test)]
        LINES.with_borrow_mut(|lines| lines.push(line));
        self.code
    }
}

// What [`Refusal::said`] was given on this thread.
#[cfg(test)]
thread_local! {
    static LINES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Logs `line` at warn, or at debug when it was said often already
/// ([`worth_saying`]): a title that retries does not flood the log, and no
/// line is lost.
fn log(call: &'static str, code: HRESULT, container: &str, line: &str) {
    static COUNTS: Mutex<Counts> = Mutex::new(Counts(Vec::new()));
    let nth = COUNTS.lock().unwrap_or_else(|e| e.into_inner()).nth(call, code, container);
    if worth_saying(nth) {
        tracing::warn!(nth, "{line}");
    } else {
        tracing::debug!(nth, "{line}");
    }
}

/// How often each call answered a code for a container. Counted apart, so
/// the first failure of another container is said whatever came before it.
struct Counts(Vec<(&'static str, HRESULT, String, u64)>);

impl Counts {
    /// What is counted, at most: the title chooses the containers' names.
    const MOST: usize = 256;

    /// Which time this is, from 1; `None` when there is no place to count it.
    fn nth(&mut self, call: &'static str, code: HRESULT, container: &str) -> Option<u64> {
        let same = |c: &&mut (&str, HRESULT, String, u64)| (c.0, c.1, c.2.as_str()) == (call, code, container);
        if let Some(counted) = self.0.iter_mut().find(same) {
            counted.3 += 1;
            return Some(counted.3);
        }
        if self.0.len() == Self::MOST {
            return None;
        }
        self.0.push((call, code, container.to_owned(), 1));
        Some(1)
    }
}

/// The first 16 and then each power of two; none of what is not counted.
fn worth_saying(nth: Option<u64>) -> bool {
    nth.is_some_and(|nth| nth <= 16 || nth.is_power_of_two())
}

fn code_name(code: HRESULT) -> &'static str {
    match code {
        INVALID_CONTAINER_NAME => "INVALID_CONTAINER_NAME",
        NO_ACCESS => "NO_ACCESS",
        OUT_OF_LOCAL_STORAGE => "OUT_OF_LOCAL_STORAGE",
        UPDATE_TOO_BIG => "UPDATE_TOO_BIG",
        QUOTA_EXCEEDED => "QUOTA_EXCEEDED",
        E_INVALIDARG => "E_INVALIDARG",
        xasync::E_ILLEGAL_METHOD_CALL => "E_ILLEGAL_METHOD_CALL",
        xasync::E_NOT_SUFFICIENT_BUFFER => "E_NOT_SUFFICIENT_BUFFER",
        _ => "error",
    }
}

/// `call` given a null handle or argument.
fn bad_argument(call: &'static str, container: &str) -> HRESULT {
    Refusal::new(E_INVALIDARG, "a null or empty argument").said(call, container)
}

/// `call` given a container name the public API does not allow.
fn bad_name(call: &'static str, container: &str) -> HRESULT {
    Refusal::new(INVALID_CONTAINER_NAME, "not a valid container name").said(call, container)
}

/// What [`put`] answered to `call`, said if it is an error.
fn written(call: &'static str, container: &str, hr: HRESULT) -> HRESULT {
    if hr < 0 {
        Refusal::new(hr, "no place for the result").said(call, container)
    } else {
        hr
    }
}

/// What starting the async call answered, said if it is an error: the title
/// then sees a failure whatever the call itself did.
fn started(call: &'static str, container: &str, hr: HRESULT) -> HRESULT {
    if hr < 0 {
        Refusal::new(hr, "the async block is null or still in use").said(call, container)
    } else {
        hr
    }
}

/// What the title is given for the result of an async call, said if it is an
/// error other than the call's own status: that one was said when it ran.
fn result_taken(call: &'static str, block: *mut AsyncBlock, hr: HRESULT) -> HRESULT {
    let own = || !block.is_null() && xasync::XAsyncGetStatus(block, false) < 0;
    if hr < 0 && hr != E_PENDING && !own() {
        Refusal::new(hr, "the result could not be handed out").said(call, "")
    } else {
        hr
    }
}

struct Provider {
    root: PathBuf,
}
struct Container {
    name: String,
    dir: PathBuf,
}
#[derive(Clone)]
struct Update {
    name: String,
    dir: PathBuf,
    display: Option<String>,
    /// Blob writes (`Some`) and deletions (`None`), in order.
    changes: Vec<(String, Option<Vec<u8>>)>,
}

/// A handle we gave out.
fn get<'a, T>(handle: *const T) -> Option<&'a T> {
    // SAFETY: handles are boxes we created and the title has not closed.
    unsafe { handle.as_ref() }
}
fn give<T>(value: T) -> *mut T {
    Box::into_raw(Box::new(value))
}
fn take<T>(handle: *mut T) {
    if !handle.is_null() {
        // SAFETY: as in `get`; closing ends the handle.
        drop(unsafe { Box::from_raw(handle) });
    }
}

impl Provider {
    /// The provider for the only user and `config` (the service
    /// configuration id), under `saves`. An empty id names no
    /// configuration, like none: as a folder name it would be the user's
    /// folder itself, where the other configurations' folders are.
    fn open(saves: &Path, config: Option<&str>) -> Result<Provider, HRESULT> {
        if saves.parent().is_none_or(|p| p.as_os_str().is_empty()) {
            return Err(Refusal::new(NO_ACCESS, "the title has no folder for saves").said("initialize", ""));
        }
        let config = config.filter(|c| !c.is_empty()).unwrap_or("default");
        let root = saves
            .join(format!("{:016X}", xuser::XUID))
            .join(file_name(config));
        std::fs::create_dir_all(&root).map_err(|e| {
            let e = at("create provider folder", &root)(e);
            let reason = Refusal::io(Some(saves), &e).reason;
            Refusal::new(NO_ACCESS, reason).said("initialize", "")
        })?;
        let _saves = turn(&root);
        containers(&root); // converts old containers now
        Ok(Provider { root })
    }

    fn remaining(&self) -> u64 {
        let _saves = turn(&self.root);
        let (used, free) = (used_bytes(&self.root), storage::disk_free(&self.root));
        if let Some(line) = low_room(used, free) {
            // The call succeeds, but a title may then not even try to save.
            log("remaining quota", S_OK, "", &line);
        }
        remaining(used, free)
    }

    fn container(&self, name: &str) -> Container {
        Container {
            name: name.to_owned(),
            dir: container_dir(&self.root, name),
        }
    }
}

/// Quota left with `used` bytes saved, or less if the host disk has only
/// `free` (`None` when it cannot be queried).
fn remaining(used: u64, free: Option<u64>) -> u64 {
    QUOTA.saturating_sub(used).min(free.unwrap_or(0))
}

/// The log's line when less is left than one update may write.
fn low_room(used: u64, free: Option<u64>) -> Option<String> {
    let left = remaining(used, free);
    let line = || format!("game save: {left} bytes left for saves: {}", room(used, free));
    (left < MAX_UPDATE as u64).then(line)
}

/// The sizes behind a quota answer, as the log reads them.
fn room(used: u64, free: Option<u64>) -> String {
    let disk = free.map_or("unknown".to_owned(), |free| format!("{free} bytes"));
    format!("{used} of {QUOTA} bytes of quota used, free on the disk: {disk}")
}

/// Why an update writing `written` bytes, `replaced` of them over blobs it
/// replaces, does not fit: past the per-user quota (`used` bytes kept), or
/// past the host disk's `free` bytes (`None`, unknown, counts as full),
/// which is not the user's quota (the new version is written before the old
/// one goes, so nothing it replaces counts there).
fn no_room(written: u64, replaced: u64, used: u64, free: Option<u64>) -> Option<Refusal> {
    let code = if written > QUOTA.saturating_sub(used) + replaced {
        QUOTA_EXCEEDED
    } else if written > free.unwrap_or(0) {
        OUT_OF_LOCAL_STORAGE
    } else {
        return None;
    };
    let room = room(used, free);
    Some(Refusal::new(code, format!("the update writes {written} bytes and replaces {replaced}: {room}")))
}

/// An update of `written` bytes past [`MAX_UPDATE`].
fn too_big(written: usize) -> Option<Refusal> {
    let reason = || format!("the update writes {written} bytes, {MAX_UPDATE} at most");
    (written > MAX_UPDATE).then(|| Refusal::new(UPDATE_TOO_BIG, reason()))
}

/// The container's folder holds another one (`held`) than `wanted`: their
/// names hash alike.
fn name_collision(held: &str, wanted: &str) -> Option<Refusal> {
    let reason = || format!("its folder holds container {held:?}, whose name hashes alike");
    (held != wanted).then(|| Refusal::new(NO_ACCESS, reason()))
}

fn io_error(call: &'static str, name: &str, dir: &Path, e: &std::io::Error) -> HRESULT {
    Refusal::io(dir.parent(), e).said(call, name)
}

/// What an update goes on from.
struct Ground {
    found: Found,
    /// The blobs of it that the update does not have, as the title knows them.
    kept: Vec<(String, Arc<Vec<u8>>)>,
    /// The title's own version as it lies there now, or the one before it where it is lost; the one there for a title that
    /// never asked.
    own: Option<Version>,
}

/// The title's version `own` with those of its blobs that the title never read, from the disk: none where their files are
/// not as they were when it was told of them.
fn read_as_it_was(own: &Version, names: &[String], found: &Found) -> std::io::Result<Option<Version>> {
    let file = |name: &String| own.blobs.iter().position(|(blob, _)| blob == name).map(|i| OsString::from(i.to_string()));
    for entry in found.versions.iter().filter(|entry| entry.number == own.number) {
        let files = match our_files_in(&entry.dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            files => files?,
        };
        let is_as_it_was = |name: &String| {
            let file = file(name);
            file.is_some_and(|file| files.get(&file).is_some_and(|now| own.files.get(&file) == Some(now)))
        };
        if names.iter().all(is_as_it_was) {
            let mut there = Version { dir: entry.dir.clone(), files, ..own.clone() };
            there.read(names)?;
            return Ok(Some(there));
        }
    }
    Ok(None)
}

/// The title's version `own` among those `found` in the container's folder `dir`, or where it is lost the one before it, by
/// its mark. (Only what becomes of them goes by this: what is in the next save does not.)
fn lies_there(dir: &Path, own: &Version, found: &Found) -> Option<Version> {
    let whole = |entry: &Entry| match holds(dir, entry) {
        Ok(Holds::Whole(version)) => Some(version),
        _ => None,
    };
    let is_it = |entry: &Entry| {
        let files = our_files_in(&entry.dir).ok()?;
        if files != own.files {
            let mut there = whole(entry)?;
            let names: Vec<String> = there.blobs.iter().map(|(name, _)| name.clone()).collect();
            there.read(&names).ok().filter(|()| own.is(&there) && files == there.files)?;
        }
        Some(Version { dir: entry.dir.clone(), next: entry.next, files, ..own.clone() })
    };
    let it = found.versions.iter().filter(|entry| entry.number == own.number).find_map(is_it);
    it.or_else(|| found.versions.iter().filter(|entry| entry.next == Some(own.id)).find_map(whole))
}

impl Update {
    #[cfg(test)]
    fn submit(&self) -> HRESULT {
        self.submit_at(&saves_lock(), Duration::ZERO)
    }

    /// Applies the update in its turn, which `place` waits for. `patience`: how long a save that it goes on from and that
    /// cannot be read just now is looked at again.
    fn submit_at(&self, place: &Place, patience: Duration) -> HRESULT {
        place.wait();
        let _alone = Alone::with(&self.dir);
        match self.apply(patience) {
            Ok(()) => S_OK,
            Err(refusal) => {
                self.lost(&refusal);
                refusal.said("submit", &self.name)
            }
        }
    }

    /// The game says that the save failed, not why: the player is told of the folder, and what to do where that is known.
    fn lost(&self, refusal: &Refusal) {
        let Some(kind) = refusal.to_tell() else { return };
        #[cfg(not(test))]
        leonida_gpu::disk::unwritable(leonida_gpu::disk::Keeps::Saves, &self.dir, &kind.into());
        #[cfg(test)]
        let _ = kind;
    }

    /// What this update goes on from (the module's head: what is in a save), looked for until then. An error where it cannot
    /// be had, or where there is another build's save that would be hidden.
    fn ground(&self, known: Option<&Known>, until: Instant) -> std::io::Result<Ground> {
        loop {
            let found = match find(&self.dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Found::default()),
                found => found,
            };
            match found.and_then(|found| self.ground_in(known, found)) {
                Err(_) if Instant::now() < until => std::thread::sleep(A_LITTLE),
                // Nothing can be read any more of what is there, and the title never asked for it.
                Err(e) if NoneIsWhole::is_all_damaged(&e) => {
                    return Ok(Ground { found: find(&self.dir)?, kept: Vec::new(), own: None });
                }
                ground => return ground,
            }
        }
    }

    fn ground_in(&self, known: Option<&Known>, found: Found) -> std::io::Result<Ground> {
        let not_in_it = |of: &Version| -> Vec<String> {
            let names = of.blobs.iter().map(|(name, _)| name);
            names.filter(|name| !self.changes.iter().any(|(change, _)| change == *name)).cloned().collect()
        };
        let of = |version: &Version, names: Vec<String>| -> Vec<(String, Arc<Vec<u8>>)> {
            names.into_iter().filter_map(|name| version.data.get(&name).cloned().map(|data| (name, data))).collect()
        };
        let Some(own) = known.and_then(|known| known.own.as_ref()) else {
            let there = match (known, newest(&self.dir, &found)) {
                (None, there) => there?,
                // The title was told that there is nothing: what it saves is all that it needs.
                (Some(_), Err(e)) if NoneIsWhole::is_another_builds(&e) => return Err(e),
                // (Another container, whose name hashes alike: it is refused.)
                (Some(_), Ok(Some(other))) if other.name != self.name => Some(other),
                (Some(_), _) => None,
            };
            let Some(mut there) = there else { return Ok(Ground { found, kept: Vec::new(), own: None }) };
            let names = not_in_it(&there);
            there.read(&names)?;
            return Ok(Ground { found, kept: of(&there, names), own: Some(there) });
        };
        let names = not_in_it(own);
        // The title read a part of its own version, and knows the rest from another: this may be of either game, and what it
        // leaves out would be of the one. It is no question where the rest is the same in both.
        let apart = known.map(|known| &known.apart).into_iter().flatten();
        let apart: BTreeMap<_, _> = apart.filter(|(name, _)| own.blobs.iter().any(|(blob, _)| blob == *name)).collect();
        if !names.is_empty() && !apart.is_empty() {
            let there = read_as_it_was(own, &apart.keys().copied().cloned().collect::<Vec<_>>(), &found)?;
            if !there.is_some_and(|there| apart.iter().all(|(name, data)| there.data.get(*name) == Some(*data))) {
                let why = "the game knows a part of this version and the rest of another, and this one has not all of it";
                return Err(std::io::Error::other(why));
            }
        }
        let unread: Vec<String> = names.iter().filter(|name| !own.data.contains_key(*name)).cloned().collect();
        let whole = if unread.is_empty() { Some(own.clone()) } else { read_as_it_was(own, &unread, &found)? };
        let kept = match whole {
            Some(whole) => of(&whole, names),
            // (As above, where it was only told of its own before.)
            None if own.data.is_empty() && known.is_some_and(|known| known.is_hidden) => Vec::new(),
            None => {
                let why = "the version that the game goes on from is gone or was written over, and this one has not all of it";
                return Err(std::io::Error::other(why));
            }
        };
        let own = lies_there(&self.dir, own, &found);
        Ok(Ground { found, kept, own })
    }

    /// Once the new save `made` is whole on the disk: what there was in the container goes, each to its place (the module's
    /// head). Gives what is to be known of those that could not be put away.
    fn put_away(&self, made: &Version, ground: &Ground, known: Option<&Known>) -> Known {
        for leftover in &ground.found.leftovers {
            let _ = std::fs::remove_dir_all(leftover);
        }
        // The title's own, which it had in mind: the save before this one, kept until the next. The one before it goes.
        let before = ground.own.as_ref().filter(|_| !known.is_some_and(Known::is_misled));
        let (mut left, mut aside, mut is_kept) = (Known::default(), Vec::new(), false);
        // (The newest first: the title's own comes before those it took the place of.)
        for entry in &ground.found.versions {
            // (Where the host does not say what is there, it is set aside or stays: nothing goes that was not seen.)
            let files = files_in(&entry.dir).ok();
            let is_ours = files.as_ref().is_some_and(are_ours_alone);
            let is_aside = |files: &Files| known.is_some_and(|known| known.is_aside(&entry.dir, files));
            let is_done_with = |files: &Files| {
                let is_marked = before.is_some_and(|before| entry.next == Some(before.id));
                let is_done_with = known.map_or(is_marked, |known| known.is_done_with(&entry.dir, files, is_marked));
                before.is_some() && is_ours && is_done_with
            };
            match files {
                Some(files) if is_ours && before.is_some_and(|before| before.dir == entry.dir && before.files == files) => {
                    // (It is the one before already where the newest was damaged: of this one now.)
                    let to = self.dir.join(format!("v{}{OLD}{:016x}", entry.number, made.id));
                    is_kept = std::fs::rename(&entry.dir, &to).is_ok();
                    if is_kept {
                        left.kept = Some((to, files));
                    } else {
                        left.replaced.insert(entry.dir.clone(), files);
                    }
                }
                Some(files) if is_aside(&files) => {
                    left.aside.extend(entry.remove(&files).err().map(|there| (there, files)));
                }
                Some(files) if is_done_with(&files) => {
                    let removed = if is_kept { entry.remove(&files) } else { Err(entry.dir.clone()) };
                    left.replaced.extend(removed.err().map(|there| (there, files)));
                }
                _ if self.is_being_put_there(entry, known) => {}
                _ => aside.push(entry),
            }
        }
        if !aside.is_empty() {
            self.set_versions_aside(&aside, ground.own.as_ref(), known, &mut left);
        }
        let first_layout = self.dir.with_file_name(file_name(&self.name));
        if first_layout.is_dir()
            && let Err(e) = set_aside(&first_layout, "a save of the first layout that could not be moved to this one")
        {
            tracing::warn!(%e, "game save: it stays where it is, for a later save");
        }
        left
    }

    /// Whether another program may be filling `entry` just now, file by file: it is not whole, it is none of the title's own,
    /// and something came into it less than a minute ago (either way: the PC's clock may be set back). It is left to it.
    fn is_being_put_there(&self, entry: &Entry, known: Option<&Known>) -> bool {
        let is_own = known.and_then(|known| known.own.as_ref()).is_some_and(|own| own.dir == entry.dir || entry.next == Some(own.id));
        let is_new = |at: std::io::Result<std::time::SystemTime>| {
            at.is_ok_and(|at| at.elapsed().unwrap_or_else(|ahead| ahead.duration()) < Duration::from_secs(60))
        };
        let is_filled = std::fs::metadata(&entry.dir).is_ok_and(|m| is_new(m.created()) || is_new(m.modified()));
        !is_own && is_filled && matches!(holds(&self.dir, entry), Ok(Holds::Torn))
    }

    /// Those of the container's versions that are not the title's to replace. Of one that another program holds a copy is set
    /// aside, once, and it goes itself with a later save; one that cannot be set aside at all stays, for that one. `own`: the
    /// title's own as it lies there.
    fn set_versions_aside(&self, these: &[&Entry], own: Option<&Version>, known: Option<&Known>, left: &mut Known) {
        let to = name_aside(&self.dir).and_then(|to| std::fs::create_dir(&to).map_err(at("create", &to)).map(|()| to));
        let mut kept_in = None;
        for entry in these {
            let moved = match &to {
                Ok(to) => entry.move_into(to).map(|files| (to, files)).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let from = entry.dir.display();
            match moved {
                Ok((to, files)) => {
                    kept_in = Some(to.as_path());
                    left.aside.extend(files.map(|files| (entry.dir.clone(), files)));
                    tracing::error!(%from, to = %to.display(), "game save: a save that was not the game's to replace is kept there");
                }
                Err(why) => {
                    tracing::warn!(at = %from, why, "game save: a save that was not the game's to replace stays there");
                }
            }
        }
        // (Only where it is empty: nothing could be moved.)
        let _ = to.as_ref().map(std::fs::remove_dir);
        // Nothing is lost to the player where the game goes on from it, having read it.
        let goes_on = |entry: &&Entry| own.is_some_and(|own| own.dir == entry.dir) && !known.is_some_and(|known| known.is_hidden);
        if !these.iter().all(goes_on) {
            tell_aside(kept_in.unwrap_or(&self.dir));
        }
    }

    /// Applies the update as one new version of the container, in its turn.
    fn apply(&self, patience: Duration) -> Result<(), Refusal> {
        let refused = |e: &std::io::Error| Refusal::io(self.dir.parent(), e);
        let known = Told::now().of(&self.dir);
        let ground = self.ground(known.as_ref(), Instant::now() + patience).map_err(|e| refused(&e))?;
        // Another container's name hashes alike: never mix the two.
        if let Some(refusal) = ground.own.as_ref().and_then(|v| name_collision(&v.name, &self.name)) {
            return Err(refusal);
        }
        // The blobs after the update.
        let mut blobs: BTreeMap<&str, &[u8]> = ground.kept.iter().map(|(name, data)| (&name[..], &data[..])).collect();
        let kept: usize = blobs.values().map(|data| data.len()).sum();
        for (name, data) in &self.changes {
            match data {
                Some(data) => blobs.insert(name, data),
                None => blobs.remove(&name[..]),
            };
        }
        let written = blobs.values().map(|data| data.len()).sum::<usize>() - kept;
        if let Some(refusal) = too_big(written) {
            return Err(refusal);
        }
        let replaced: u64 = ground.own.as_ref().map_or(0, |v| {
            let changed = v.blobs.iter().filter(|(n, _)| self.changes.iter().any(|(c, _)| c == n));
            changed.map(|(_, size)| size).sum()
        });
        let root = self.dir.parent().unwrap_or(&self.dir);
        // (The unchanged blobs are written as well.)
        let free = storage::disk_free(root).map(|free| free.saturating_sub(kept as u64));
        if let Some(refusal) = no_room(written as u64, replaced, used_bytes(root), free) {
            return Err(refusal);
        }
        let own = known.as_ref().and_then(|known| known.own.as_ref()).or(ground.own.as_ref());
        let display = self.display.as_deref().or(own.map(|v| v.display.as_str()));
        // (Above one set aside as well: a file of it that a program puts back is not taken for the newest.)
        let Some(number) = ground.found.highest.checked_add(1) else {
            return Err(Refusal::new(NO_ACCESS, "no version number is left above the highest one"));
        };
        let rename = |from: &Path, to: &Path| std::fs::rename(from, to);
        let blobs: Vec<_> = blobs.into_iter().map(|(name, data)| (name, Source::Data(data))).collect();
        let made = make(&self.dir, number, &self.name, display.unwrap_or(""), &blobs, rename).map_err(|e| refused(&e))?;
        if !ground.kept.is_empty() {
            let (saved, left_out) = (self.changes.len(), ground.kept.len());
            tracing::info!(container = %self.name, saved, left_out, "game save: the game saved a part, the rest is as it had it");
        }
        // The save is made, and stays made whatever becomes of what was there before.
        let left = self.put_away(&made, &ground, known.as_ref());
        Told::now().wrote(&self.dir, Known { own: Some(made), ..left });
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn a_bad_newer_version_does_not_displace_the_last_complete_save() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-recover-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "test");
    commit(&dir, 1, "test", "", &[("checkpoint", Source::Data(b"last good"))]).unwrap();
    std::fs::create_dir(dir.join("v2")).unwrap();
    std::fs::write(dir.join("v2/manifest"), b"torn").unwrap();
    std::fs::create_dir(dir.join("v3")).unwrap();
    std::fs::write(dir.join("v3/manifest"), manifest("test", "", &["missing"])).unwrap();
    commit(&dir, 4, "another slot", "", &[("checkpoint", Source::Data(b"wrong slot"))]).unwrap();
    std::fs::create_dir(dir.join("v09")).unwrap();
    let c = Container { dir: dir.clone(), name: "test".into() };
    assert_eq!(read(&c, None).unwrap()[0].1, b"last good");
    let update = Update { dir: dir.clone(), name: "test".into(), display: None,
        changes: vec![("checkpoint".into(), Some(b"next".to_vec()))] };
    assert_eq!(update.submit(), S_OK);
    assert!(dir.join("v5/manifest").is_file());
    assert_eq!(read(&c, None).unwrap()[0].1, b"next");
    assert!(dir.join("v09").is_dir());
    std::fs::remove_dir_all(root).unwrap();
}

/// A torn newest version (its count no longer matches) is skipped when
/// reading, yet keeps its number: the next save goes above it, succeeds and
/// is read back.
#[cfg(test)]
#[test]
fn a_save_after_a_torn_newest_version_is_read_back() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-torn-next-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-b");
    commit(&dir, 10, "box-b", "", &[("a", Source::Data(b"ten"))]).unwrap();
    commit(&dir, 11, "box-b", "", &[("a", Source::Data(b"eleven"))]).unwrap();
    std::fs::write(dir.join("v11").join(BLOB_COUNT), 2_u32.to_le_bytes()).unwrap();
    let c = Container { dir: dir.clone(), name: "box-b".into() };
    assert_eq!(read(&c, None).unwrap()[0].1, b"ten");
    let update = Update { dir: dir.clone(), name: "box-b".into(), display: None,
        changes: vec![("a".into(), Some(b"twelve".to_vec()))] };
    assert_eq!(update.submit(), S_OK);
    assert_eq!(read(&c, None).unwrap()[0].1, b"twelve");
    assert!(dir.join("v12").is_dir());
    std::fs::remove_dir_all(root).unwrap();
}

/// A directory already under the number a save picks (a version the scan
/// did not see) is neither reused nor replaced: renaming the staged version
/// onto it failed (ERROR_DIR_NOT_EMPTY). The save goes to the next free
/// number, reads back, and the directory stays as it was.
#[cfg(test)]
#[test]
fn a_save_never_reuses_a_version_directory_that_is_already_there() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-taken-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-c");
    commit(&dir, 1, "box-c", "", &[("a", Source::Data(b"first"))]).unwrap();
    commit(&dir, 2, "box-c", "", &[("a", Source::Data(b"torn"))]).unwrap();
    std::fs::write(dir.join("v2").join(BLOB_COUNT), 7_u32.to_le_bytes()).unwrap();
    let result = commit(&dir, 2, "box-c", "", &[("a", Source::Data(b"next"))]);
    let kept = std::fs::read(dir.join("v2").join("0"));
    let leftovers = std::fs::read_dir(&dir).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".new")).count();
    let c = Container { dir: dir.clone(), name: "box-c".into() };
    let read = read(&c, None);
    let _ = std::fs::remove_dir_all(&root);
    result.expect("the save is committed");
    assert_eq!(read.unwrap()[0].1, b"next");
    assert_eq!(kept.unwrap(), b"torn", "the directory already there is left as it was");
    assert_eq!(leftovers, 0);
}

/// A commit whose rename meets a target that appeared after the scan, with
/// the error `refusal` gives: the save lands on the next number and the
/// entry in the way is left as it was. Returns the result, whether the save
/// landed on v2 and reads back, whether v1 is kept, and the `.new` entries
/// left.
#[cfg(test)]
fn commit_past_a_late_target(
    tag: &str,
    refusal: std::io::ErrorKind,
    put_in_the_way: bool,
) -> (std::io::Result<()>, bool, bool, usize) {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-late-{tag}-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-a");
    let mut first = true;
    let result = commit_with(&dir, 1, "box-a", "", &[("a", Source::Data(b"data"))], |from, to| {
        if !std::mem::take(&mut first) {
            return std::fs::rename(from, to);
        }
        if put_in_the_way {
            std::fs::create_dir(to)?;
            std::fs::write(to.join("0"), b"in the way")?;
        }
        Err(std::io::Error::new(refusal, "refused by the test"))
    });
    let landed = std::fs::read(dir.join("v2").join("0")).is_ok_and(|d| d == b"data");
    let kept = std::fs::read(dir.join("v1").join("0")).is_ok_and(|d| d == b"in the way");
    let left = std::fs::read_dir(&dir).map(|d| d.flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".new")).count()).unwrap_or(0);
    let _ = std::fs::remove_dir_all(&root);
    (result, landed, kept, left)
}

/// A target another save committed between the scan and the rename
/// ("already exists") is stepped over.
#[cfg(test)]
#[test]
fn a_target_taken_after_the_scan_is_stepped_over() {
    let (result, landed, kept, left) = commit_past_a_late_target("taken", std::io::ErrorKind::AlreadyExists, true);
    result.expect("the save goes to the next number");
    assert!(landed, "the save is v2");
    assert!(kept, "the entry in the way is left as it was");
    assert_eq!(left, 0);
}

/// A rename refused for another reason while the target is in the way (an
/// entry pending deletion is refused, access denied, not reported as there)
/// is stepped over too: it failed the save, where the scan skipped the
/// number.
#[cfg(test)]
#[test]
fn a_target_in_the_way_refused_otherwise_is_stepped_over() {
    let (result, landed, kept, left) = commit_past_a_late_target("refused", std::io::ErrorKind::PermissionDenied, true);
    result.expect("the save goes to the next number");
    assert!(landed, "the save is v2");
    assert!(kept, "the entry in the way is left as it was");
    assert_eq!(left, 0);
}

/// A rename refused while the target is free is a real error: the save
/// fails with it and leaves nothing staged, no number is skipped.
#[cfg(test)]
#[test]
fn a_rename_refused_onto_a_free_target_fails_the_save() {
    let (result, landed, _, left) = commit_past_a_late_target("free", std::io::ErrorKind::PermissionDenied, false);
    let e = result.expect_err("the rename was refused");
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
    assert!(e.to_string().starts_with("commit "), "{e}");
    assert!(!landed);
    assert_eq!(left, 0);
}

/// After a skip, a version that appeared since the scan (here an empty
/// `v2`, made while the rename onto `v1` was refused) is checked again and
/// stepped over: no rename is tried onto it, it is left empty, and the save
/// lands on `v3`.
#[cfg(test)]
#[test]
fn a_version_that_appears_after_a_skip_is_never_renamed_onto() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-appeared-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-a");
    let mut targets = Vec::new();
    let result = commit_with(&dir, 1, "box-a", "", &[("a", Source::Data(b"data"))], |from, to| {
        targets.push(to.to_path_buf());
        if targets.len() > 1 {
            return std::fs::rename(from, to);
        }
        // Another save took v1, and an empty v2 appeared meanwhile.
        std::fs::create_dir(to)?;
        std::fs::write(to.join("0"), b"in the way")?;
        std::fs::create_dir(dir.join("v2"))?;
        Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "refused by the test"))
    });
    let landed = std::fs::read(dir.join("v3").join("0")).is_ok_and(|d| d == b"data");
    let still_empty = std::fs::read_dir(dir.join("v2")).is_ok_and(|mut d| d.next().is_none());
    let left = std::fs::read_dir(&dir).map(|d| d.flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".new")).count()).unwrap_or(0);
    let _ = std::fs::remove_dir_all(&root);
    result.expect("the save goes to the next free number");
    assert_eq!(targets, [dir.join("v1"), dir.join("v3")], "no rename onto the v2 that appeared");
    assert!(landed, "the save is v3");
    assert!(still_empty, "the v2 that appeared is left as it was");
    assert_eq!(left, 0);
}

/// Blob files are named by their index in the version, never by the blob's
/// name: names written twice in one update, kept and rewritten, or
/// differing only by case (one file name on NTFS) never meet at one file.
#[cfg(test)]
#[test]
fn colliding_blob_names_in_one_update_do_not_meet_at_one_file() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-collide-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-c");
    commit(&dir, 1, "box-c", "", &[("Data", Source::Data(b"old")), ("data", Source::Data(b"kept"))]).unwrap();
    let update = Update { dir: dir.clone(), name: "box-c".into(), display: None, changes: vec![
        ("Data".into(), Some(b"first".to_vec())),
        ("Data".into(), Some(b"last".to_vec())),
        ("DATA".into(), Some(b"upper".to_vec())),
    ] };
    let hr = update.submit();
    let c = Container { dir: dir.clone(), name: "box-c".into() };
    let read = read(&c, None);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(hr, S_OK);
    let expected: Vec<(String, Vec<u8>)> = [("DATA", &b"upper"[..]), ("Data", b"last"), ("data", b"kept")]
        .iter().map(|(n, d)| ((*n).to_owned(), d.to_vec())).collect();
    assert_eq!(read.unwrap(), expected);
}

/// An update that leaves a blob out which the title was only told of, and whose file is gone: it is refused, says why, and
/// leaves nothing staged. (It was linked from the version before, and the error named the step and both paths.)
#[cfg(test)]
#[test]
fn an_update_without_a_blob_that_is_gone_is_refused_and_says_why() {
    let saves = Saves::new("keep");
    let dir = saves.dir("box-a");
    commit(&dir, 1, "box-a", "", &[("a", Source::Data(b"old")), ("b", Source::Data(b"kept"))]).unwrap();
    assert_eq!(saves.shown(None), ["box-a"]);
    std::fs::remove_file(dir.join("v1").join("1")).unwrap();
    lines();
    assert_eq!(saves.save_with("box-a", b"new", Duration::ZERO), NO_ACCESS);
    let said = lines();
    assert!(said[0].contains("the version that the game goes on from is gone"), "{said:?}");
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["v1"]);
    saves.end();
}

/// A container folder whose name is taken by a file fails at the step that
/// creates it, with its path, the host's own error kind and what is there.
#[cfg(all(test, windows))]
#[test]
fn a_file_in_place_of_the_container_folder_is_named() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-parent-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-a");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&dir, b"not a folder").unwrap();
    let result = commit(&dir, 1, "box-a", "", &[("a", Source::Data(b"data"))]);
    let host = std::fs::create_dir_all(&dir).expect_err("the host refuses it too").kind();
    let _ = std::fs::remove_dir_all(&root);
    let e = result.expect_err("the container folder cannot be made");
    assert_eq!(e.kind(), host, "{e}");
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{e}");
    let message = e.to_string();
    assert!(message.starts_with(&format!("create container folder {} (a file there)", dir.display())), "{message}");
}

/// A `v<N>.new` an earlier save left and that cannot be removed (here a
/// file of that name; a file in a folder held open does the same) does not
/// block saving: staging into it failed (ERROR_DIRECTORY), and so did
/// every later save, since the scan cannot remove it either.
#[cfg(test)]
#[test]
fn a_stuck_staging_leftover_does_not_block_saving() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-stuck-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-b");
    commit(&dir, 11, "box-b", "", &[("a", Source::Data(b"eleven"))]).unwrap();
    std::fs::write(dir.join("v12.new"), b"not a folder").unwrap();
    let update = Update { dir: dir.clone(), name: "box-b".into(), display: None,
        changes: vec![("a".into(), Some(b"twelve".to_vec()))] };
    let first = update.submit();
    let second = update.submit();
    let c = Container { dir: dir.clone(), name: "box-b".into() };
    let read = read(&c, None);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!((first, second), (S_OK, S_OK));
    assert_eq!(read.unwrap()[0].1, b"twelve");
}

/// A commit tries its number and the 64 above it, then gives up in finite
/// time: with v1 to v64 taken it lands on v65, with v1 to v65 taken it fails
/// ("already exists": every name was simply taken) and leaves nothing
/// staged.
#[cfg(test)]
#[test]
fn a_commit_gives_up_after_its_tries_and_leaves_nothing_staged() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-bound-{}-{unique}", std::process::id()));
    let outcome = |taken: u64| {
        let dir = container_dir(&root.join(taken.to_string()), "box-a");
        for n in 1..=taken {
            std::fs::create_dir_all(dir.join(format!("v{n}"))).unwrap();
        }
        let result = commit(&dir, 1, "box-a", "", &[("a", Source::Data(b"data"))]);
        let staged = std::fs::read_dir(&dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".new")).count();
        let landed = dir.join(format!("v{}", taken + 1)).join(MANIFEST).is_file();
        (result, staged, landed)
    };
    let (fits, fits_staged, landed) = outcome(COMMIT_TRIES);
    let (full, full_staged, _) = outcome(COMMIT_TRIES + 1);
    let _ = std::fs::remove_dir_all(&root);
    fits.expect("v65 is free");
    assert!(landed, "the save is v65");
    let e = full.expect_err("v1 to v65 are taken");
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{e}");
    assert!(e.to_string().contains("v1..=v65"), "{e}");
    assert_eq!((fits_staged, full_staged), (0, 0));
}

/// When numbers are out of reach for a real reason (here a stuck `v<N>.new`
/// that cannot be removed), running out of tries reports that error, its
/// kind and the step and path it came from, not "already exists".
#[cfg(test)]
#[test]
fn running_out_of_numbers_reports_the_real_cause() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-cause-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "box-a");
    std::fs::create_dir_all(&dir).unwrap();
    for n in 1..=COMMIT_TRIES + 1 {
        std::fs::write(dir.join(format!("v{n}.new")), b"not a folder").unwrap();
    }
    let host = std::fs::remove_dir_all(dir.join("v65.new")).expect_err("the host cannot remove it").kind();
    let result = commit(&dir, 1, "box-a", "", &[("a", Source::Data(b"data"))]);
    let _ = std::fs::remove_dir_all(&root);
    let e = result.expect_err("no number is usable");
    assert_eq!(e.kind(), host, "{e}");
    assert_ne!(e.kind(), std::io::ErrorKind::AlreadyExists, "{e}");
    let message = e.to_string();
    assert!(message.contains(&format!("remove leftover {}", dir.join("v65.new").display())), "{message}");
}

/// A delete tries `.gone` and the 64 names after it, then gives up in finite
/// time with the container left as it was: with `.gone` to `.63.gone` stuck
/// it goes through, with `.64.gone` stuck too it fails.
#[cfg(test)]
#[test]
fn a_delete_gives_up_after_its_tries() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-gone-bound-{}-{unique}", std::process::id()));
    let outcome = |stuck: u64| {
        let root = root.join(stuck.to_string());
        let dir = container_dir(&root, "box-a");
        commit(&dir, 1, "box-a", "", &[("a", Source::Data(b"data"))]).unwrap();
        for n in 0..stuck {
            let gone = if n == 0 { dir.with_extension("gone") } else { dir.with_extension(format!("{n}.gone")) };
            std::fs::write(gone, b"not a folder").unwrap();
        }
        (delete(&root, "box-a"), dir.exists())
    };
    let fits = outcome(COMMIT_TRIES);
    let full = outcome(COMMIT_TRIES + 1);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(fits, (S_OK, false));
    assert_eq!(full, (NO_ACCESS, true));
}

/// A `.gone` folder an earlier delete could not remove (a file in it held
/// open) does not block the next delete of the container: renaming onto
/// it failed (ERROR_DIR_NOT_EMPTY).
#[cfg(all(test, windows))]
#[test]
fn a_leftover_gone_folder_does_not_block_a_delete() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-gone-{}-{unique}", std::process::id()));
    let dir = container_dir(&root, "slot");
    commit(&dir, 1, "slot", "", &[("a", Source::Data(b"data"))]).unwrap();
    let gone = dir.with_extension("gone");
    std::fs::create_dir_all(&gone).unwrap();
    std::fs::write(gone.join("0"), b"held").unwrap();
    let hr = {
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(gone.join("0"));
        let _held = held.unwrap();
        delete(&root, "slot")
    };
    let still_there = dir.exists();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(hr, S_OK);
    assert!(!still_there);
}

/// A newer version whose manifest lost its tail does not displace the last
/// complete save. Cut at a string boundary, the manifest still parses, with
/// fewer blob names (or none) whose files the version holds, and before the
/// count it was read as the whole save, pruning the older one.
#[cfg(test)]
#[test]
fn a_newer_version_with_a_torn_manifest_does_not_displace_the_last_complete_save() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let base = std::env::temp_dir().join(format!("leonida-torn-{}-{unique}", std::process::id()));
    let full = manifest("slot", "Slot", &["a", "b", "c"]);
    let mut displaced = Vec::new();
    for cut in 0..full.len() {
        let root = base.join(cut.to_string());
        let dir = container_dir(&root, "slot");
        let old = [("a", Source::Data(b"old a")), ("b", Source::Data(b"old b")), ("c", Source::Data(b"old c"))];
        commit(&dir, 1, "slot", "Slot", &old).unwrap();
        let new = [("a", Source::Data(b"new a")), ("b", Source::Data(b"new b")), ("c", Source::Data(b"new c"))];
        commit(&dir, 2, "slot", "Slot", &new).unwrap();
        std::fs::write(dir.join("v2").join(MANIFEST), &full[..cut]).unwrap();
        let c = Container { dir: dir.clone(), name: "slot".into() };
        let read = read(&c, None);
        if !dir.join("v1").is_dir() || read.as_ref().map_or(true, |b| b.len() != 3 || b[0].1 != b"old a") {
            displaced.push(cut);
        }
    }
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(displaced, [0_usize; 0], "cuts of {} bytes that displaced v1", full.len());
}

/// A newer version whose manifest kept its length but had its end
/// overwritten with zeros (the file's size was written, its last blocks
/// were not) does not displace the last complete save either. Zeroed bytes
/// often still parse with the same number of names, so the count alone
/// lets them through and v1 was pruned, its blobs unreachable.
#[cfg(test)]
#[test]
fn a_newer_version_whose_manifest_end_was_zeroed_does_not_displace_the_last_complete_save() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let base = std::env::temp_dir().join(format!("leonida-zeroed-{}-{unique}", std::process::id()));
    let full = manifest("slot", "Slot", &["a", "bb", "ccc"]);
    let mut displaced = Vec::new();
    for zeroed in 1..=full.len() {
        let root = base.join(zeroed.to_string());
        let dir = container_dir(&root, "slot");
        let old = [("a", Source::Data(b"old a")), ("bb", Source::Data(b"old b")), ("ccc", Source::Data(b"old c"))];
        commit(&dir, 1, "slot", "Slot", &old).unwrap();
        let new = [("a", Source::Data(b"new a")), ("bb", Source::Data(b"new b")), ("ccc", Source::Data(b"new c"))];
        commit(&dir, 2, "slot", "Slot", &new).unwrap();
        let mut bytes = full.clone();
        bytes[full.len() - zeroed..].fill(0);
        std::fs::write(dir.join("v2").join(MANIFEST), &bytes).unwrap();
        let c = Container { dir: dir.clone(), name: "slot".into() };
        let read = read(&c, None);
        let whole = read.as_ref().is_ok_and(|b| {
            let names: Vec<&str> = b.iter().map(|(n, _)| n.as_str()).collect();
            names == ["a", "bb", "ccc"] && b[0].1 == b"old a"
        });
        if !dir.join("v1").is_dir() || !whole {
            displaced.push(zeroed);
        }
    }
    let _ = std::fs::remove_dir_all(&base);
    assert_eq!(displaced, [0_usize; 0], "zeroed tails (of {} bytes) that displaced v1", full.len());
}

/// A version written with the count but before the hash (no `hash` file)
/// still loads; a hash that does not match, or was itself cut short, is
/// skipped. A torn version is reported at warn level once per path.
#[cfg(test)]
#[test]
fn the_manifest_hash_keeps_saves_without_it_readable() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-hash-{}-{unique}", std::process::id()));
    let first = |dir: &Path| {
        let c = Container { dir: dir.to_owned(), name: "s".into() };
        let blobs = read(&c, None).unwrap();
        (blobs[0].0.clone(), String::from_utf8(blobs[0].1.clone()).unwrap())
    };

    let dir = container_dir(&root.join("old"), "s");
    commit(&dir, 1, "s", "", &[("a", Source::Data(b"kept"))]).unwrap();
    let written = std::fs::read(dir.join("v1").join(MANIFEST)).unwrap();
    assert_eq!(std::fs::read(dir.join("v1").join(MANIFEST_HASH)).unwrap(), fnv1a(&written).to_le_bytes());
    std::fs::remove_file(dir.join("v1").join(MANIFEST_HASH)).unwrap();
    assert_eq!(first(&dir), ("a".to_owned(), "kept".to_owned()));

    for hash in [&1_u64.to_le_bytes()[..], &[1, 2, 3][..], &[][..]] {
        let dir = container_dir(&root.join(hash.len().to_string()), "s");
        commit(&dir, 1, "s", "", &[("a", Source::Data(b"good"))]).unwrap();
        commit(&dir, 2, "s", "", &[("a", Source::Data(b"newer"))]).unwrap();
        std::fs::write(dir.join("v2").join(MANIFEST_HASH), hash).unwrap();
        assert_eq!(first(&dir), ("a".to_owned(), "good".to_owned()), "hash {hash:?}");
        assert!(dir.join("v1").is_dir());
    }
    std::fs::remove_dir_all(root).unwrap();

    let version = Path::new("leonida-torn-report-test").join(unique.to_string());
    assert!(first_torn_report(&version));
    assert!(!first_torn_report(&version));
    assert!(first_torn_report(&version.join("other")));
}

/// The count sits beside the manifest, which keeps its bytes, so a build
/// without the count still reads the saves this one writes. A version from
/// before the count (no `blobs` file) and an empty save still load; a count
/// that does not match, or was itself cut short, is skipped.
#[cfg(test)]
#[test]
fn the_blob_count_keeps_old_and_empty_saves_readable() {
    assert_eq!(manifest("s", "", &["ab"]), b"\x01\0\0\0s\0\0\0\0\x02\0\0\0ab");
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-count-{}-{unique}", std::process::id()));
    let names = |dir: &Path, name: &str| {
        let c = Container { dir: dir.to_owned(), name: name.into() };
        read(&c, None)
            .unwrap()
            .into_iter()
            .map(|(n, d)| (n, String::from_utf8(d).unwrap()))
            .collect::<Vec<_>>()
    };

    // Written before the count.
    let dir = container_dir(&root, "old");
    commit(&dir, 1, "old", "", &[("a", Source::Data(b"kept"))]).unwrap();
    assert_eq!(std::fs::read(dir.join("v1").join(BLOB_COUNT)).unwrap(), 1_u32.to_le_bytes());
    std::fs::remove_file(dir.join("v1").join(BLOB_COUNT)).unwrap();
    assert_eq!(names(&dir, "old"), [("a".to_owned(), "kept".to_owned())]);

    // An empty save is a whole one.
    let dir = container_dir(&root, "empty");
    commit(&dir, 1, "empty", "", &[("a", Source::Data(b"first"))]).unwrap();
    commit(&dir, 2, "empty", "", &[]).unwrap();
    assert!(names(&dir, "empty").is_empty());
    assert!(dir.join("v1").exists(), "asking takes nothing away");

    // A count that does not match the manifest, or is cut short.
    for count in [&2_u32.to_le_bytes()[..], &[1, 0][..], &[][..]] {
        let dir = container_dir(&root.join(count.len().to_string()), "bad");
        commit(&dir, 1, "bad", "", &[("a", Source::Data(b"good"))]).unwrap();
        commit(&dir, 2, "bad", "", &[("a", Source::Data(b"newer"))]).unwrap();
        std::fs::write(dir.join("v2").join(BLOB_COUNT), count).unwrap();
        assert_eq!(names(&dir, "bad"), [("a".to_owned(), "good".to_owned())], "count {count:?}");
        assert!(dir.join("v1").is_dir());
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// A blob of the old layout that cannot be read now (another program
/// holds it open) stops the move: the old folder stays as it is, and the
/// move is made whole at a later open. Before, the blob was left out of the
/// new version, and the next open deleted the old folder with it.
#[cfg(all(test, windows))]
#[test]
fn a_blob_that_cannot_be_read_is_not_lost_when_the_old_layout_is_moved() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-migrate-{}-{unique}", std::process::id()));
    let old = root.join(file_name("slot"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join(file_name("a")), b"first").unwrap();
    std::fs::write(old.join(file_name("b")), b"second").unwrap();
    std::fs::write(old.join(".display"), b"Slot").unwrap();
    {
        // Open with no sharing, as a scanner or a backup tool may hold it.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(old.join(file_name("b")));
        let _held = held.unwrap();
        let _ = migrate(&root, "slot", &old);
    }
    let found = containers(&root);
    let c = Container { dir: container_dir(&root, "slot"), name: "slot".into() };
    let blobs = read(&c, None);
    let _ = std::fs::remove_dir_all(&root);
    let blobs = blobs.expect("the container is there");
    let names: Vec<&str> = blobs.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(blobs[1].1, b"second");
    assert_eq!(found.len(), 1, "{found:?}");
}

/// If a crash happens after `migrate` commits `v1` to the new folder and before
/// it removes the old one, `containers` sees both folders on the next scan and
/// must still report the container once (not double-count it in `used_bytes` or
/// emit duplicate entries during enumeration).
#[cfg(test)]
#[test]
fn crash_after_migration_commit_does_not_duplicate_container() {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("leonida-mig-dedup-{}-{unique}", std::process::id()));
    let old = root.join(file_name("slot"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join(file_name("a")), b"data").unwrap();
    let dir = container_dir(&root, "slot");
    commit(&dir, 1, "slot", "", &[("a", Source::Data(b"data"))]).unwrap();

    let found = containers(&root);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0], ("slot".to_owned(), dir.clone()));
    assert!(!old.exists(), "old folder should be removed during recovery");

    // Re-create the crash-after-commit state to verify `used_bytes` does not double-count.
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join(file_name("a")), b"data").unwrap();
    let used = used_bytes(&root);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(used, 4);
}

/// Deletes a container: renamed away (one step), then removed. One that the title was not shown, or that is damaged, is set
/// aside instead: told that there is none, it may clear the place before it begins anew.
fn delete(root: &Path, name: &str) -> HRESULT {
    let _saves = turn(root);
    let dir = container_dir(root, name);
    let refused = |e: std::io::Error| io_error("delete", name, &dir, &e);
    // (Whatever is there from here on came after it was told that there is nothing any more.)
    let is_gone = || {
        Told::now().deleted(&dir);
        S_OK
    };
    let found = match find(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return is_gone(),
        Err(e) => return refused(e),
        Ok(found) => found,
    };
    let known = Told::now().of(&dir);
    let is_the_titles = match newest(&dir, &found) {
        Ok(Some(version)) if version.name == name => {
            let is_other = |entry: &Entry| {
                let Ok(files) = files_in(&entry.dir) else { return true };
                let is_marked = entry.next == Some(version.id);
                let is_done_with = known.as_ref().map_or(is_marked, |known| known.is_done_with(&entry.dir, &files, is_marked));
                let is_ours = are_ours_alone(&files) && (entry.dir == version.dir || is_done_with);
                !is_ours && !known.as_ref().is_some_and(|known| known.is_aside(&entry.dir, &files))
            };
            let goes_on = known.as_ref().is_none_or(|known| known.has(&version) && !known.is_misled());
            goes_on && !found.has_more && !found.versions.iter().any(is_other)
        }
        Ok(_) => return is_gone(),
        Err(e) if NoneIsWhole::is_all_damaged(&e) => false,
        Err(e) => return refused(e),
    };
    if !is_the_titles {
        if let Err(e) = set_aside(&dir, "the title deletes it, and was not shown all that is there") {
            return refused(e);
        }
        return is_gone();
    }
    // A `.gone` an earlier delete could not remove (a file in it held open)
    // takes no part: the rename goes to the first free name instead.
    let gone_name = |n: u64| match n {
        0 => dir.with_extension("gone"),
        n => dir.with_extension(format!("{n}.gone")),
    };
    let mut real = None;
    let mut reason = String::new();
    let mut gone = None;
    for n in 0..=COMMIT_TRIES {
        match clear_leftover(&gone_name(n)) {
            Ok(()) => {
                gone = Some(gone_name(n));
                break;
            }
            Err(why) => {
                reason = why.to_string();
                if let InTheWay::Failed(e) = why {
                    real = Some(e);
                }
            }
        }
    }
    let Some(gone) = gone else {
        let tried = dir.display();
        let e = exhausted(format_args!("no free name to delete {tried} as (.gone to .{COMMIT_TRIES}.gone)"), real);
        return io_error("delete", name, &dir, &e);
    };
    if gone != gone_name(0) {
        tracing::warn!(
            dir = %dir.display(),
            wanted = %gone_name(0).display(),
            taken = %gone.display(),
            %reason,
            "game save: delete name in the way, the next free one used"
        );
    }
    if let Err(e) = rename_in_time(&dir, &gone, TITLES_PATIENCE, |from, to| std::fs::rename(from, to)) {
        let e = wrap(e, format_args!("delete {} as {}", dir.display(), gone.display()), &gone);
        return io_error("delete", name, &dir, &e);
    }
    let _ = std::fs::remove_dir_all(&gone);
    is_gone()
}

/// Reads the named blobs (all of them for `None`) of a container: all of one version, which nobody wrote into meanwhile.
fn read(c: &Container, names: Option<Vec<String>>) -> Result<Vec<(String, Vec<u8>)>, HRESULT> {
    read_for(c, names, |_| true)
}

/// [`read`], `takes` whether the title is given what was read: it may only want to know how much there is.
fn read_for(
    c: &Container,
    names: Option<Vec<String>>,
    takes: impl FnOnce(&[(String, Vec<u8>)]) -> bool,
) -> Result<Vec<(String, Vec<u8>)>, HRESULT> {
    let _saves = turn(&c.dir);
    let root = c.dir.parent().unwrap_or(&c.dir);
    let read = Told::look_again(&c.dir, Instant::now() + READ_PATIENCE, || {
        let Some(mut version) = container_now(root, &c.name)? else { return Ok(None) };
        let names = names.clone().unwrap_or_else(|| version.blobs.iter().map(|(name, _)| name.clone()).collect());
        version.read(&names)?;
        Ok(Some((version, names)))
    });
    let (version, names) = match read {
        Ok(Some(read)) => read,
        other => {
            Told::now().nothing(&c.dir);
            return Err(other.map_or_else(|e| unread(&c.name, &c.dir, "read", &e), |_| BLOB_NOT_FOUND));
        }
    };
    let blob = |name: String| version.data.get(&name).map(|data| data.to_vec()).map(|data| (name, data)).ok_or(BLOB_NOT_FOUND);
    let blobs: Result<Vec<_>, HRESULT> = names.into_iter().map(blob).collect();
    let is_given = blobs.as_ref().is_ok_and(|blobs| !blobs.is_empty() && takes(blobs));
    if is_given && version.data.len() < version.blobs.len() {
        let (asked, of) = (version.data.len(), version.blobs.len());
        tracing::info!(container = %c.name, asked, of, "game save: the game read a part");
    }
    Told::now().shown(&c.dir, &version, is_given);
    blobs
}

impl Container {
    /// The container's version as the title is shown it, waited for until then; none where there is none, and an error, which
    /// is said, where it cannot be read.
    fn now(&self, until: Instant, call: &'static str) -> Result<Option<Version>, HRESULT> {
        let root = self.dir.parent().unwrap_or(&self.dir);
        let version = Told::look_again(&self.dir, until, || container_now(root, &self.name));
        match &version {
            Ok(Some(version)) => Told::now().shown(&self.dir, version, false),
            _ => Told::now().nothing(&self.dir),
        }
        version.map_err(|e| unread(&self.name, &self.dir, call, &e))
    }
}

/// A save that is there and that the title cannot be shown: said in the log and to the player, who would take it for lost.
fn unread(name: &str, dir: &Path, call: &'static str, e: &std::io::Error) -> HRESULT {
    #[cfg(not(test))]
    leonida_gpu::disk::of_a_save("notice.save.unread", dir);
    io_error(call, name, dir, e)
}

/// One blob as the public API lays it out: name, size, data.
const BLOB: usize = 24;

/// Blobs laid out as the title reads them: the blob array, then each name
/// (NUL-terminated) and its data, with pointers `base` plus offset.
fn layout(blobs: &[(String, Vec<u8>)], base: usize) -> Vec<u8> {
    let mut out = vec![0u8; blobs.len() * BLOB];
    for (i, (name, data)) in blobs.iter().enumerate() {
        let name_at = base + out.len();
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        let data_at = base + out.len();
        out.extend_from_slice(data);
        let entry = &mut out[i * BLOB..(i + 1) * BLOB];
        entry[..8].copy_from_slice(&name_at.to_le_bytes());
        entry[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
        entry[16..].copy_from_slice(&data_at.to_le_bytes());
    }
    out
}

/// The names a title passes (`count` strings, or all blobs if null).
fn names(names: *const *const c_char, count: u32) -> Option<Vec<String>> {
    if names.is_null() {
        return None;
    }
    // SAFETY: the title passes `count` strings.
    let names = unsafe { std::slice::from_raw_parts(names, count as usize) };
    Some(names.iter().map(|&n| text(n).unwrap_or_default()).collect())
}

type This = *const Object;
type ContainerCallback = extern "system" fn(*const ContainerInfo, *mut c_void) -> bool;
type BlobCallback = extern "system" fn(*const BlobInfo, *mut c_void) -> bool;

#[repr(C)]
pub struct ContainerInfo {
    pub name: *const c_char,
    pub display_name: *const c_char,
    pub blob_count: u32,
    pub total_size: u64,
    pub last_modified: i64,
    pub needs_sync: bool,
}

#[repr(C)]
pub struct BlobInfo {
    pub name: *const c_char,
    pub size: u32,
}

/// Calls `callback` with the information of each container that passes
/// `keep` until it returns false; never under our lock (it may call us).
fn report(root: &Path, only: Option<&str>, context: *mut c_void, callback: ContainerCallback) {
    let infos: Vec<(CString, CString, u32, u64, i64)> = {
        let _saves = turn(root);
        let listed: Vec<Version> = match only {
            Some(name) => {
                let one = Container { dir: container_dir(root, name), name: name.to_owned() };
                one.now(Instant::now() + READ_PATIENCE, "container info").ok().flatten().into_iter().collect()
            }
            None => {
                let listed = containers_told(root, READ_PATIENCE, &mut |dir, e| {
                    unread(&dir.file_name().unwrap_or_default().to_string_lossy(), dir, "enumerate containers", e);
                });
                let listed: Vec<_> = listed.into_iter().map(|(name, v)| (container_dir(root, &name), v)).collect();
                Told::now().all(root, &listed);
                listed.into_iter().map(|(_, version)| version).collect()
            }
        };
        listed
            .into_iter()
            .map(|v| {
                let modified = std::fs::metadata(v.dir.join(MANIFEST))
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs() as i64);
                let count = v.blobs.len() as u32;
                (cstring(&v.name), cstring(&v.display), count, v.size(), modified)
            })
            .collect()
    };
    for (name, display, blob_count, total_size, last_modified) in &infos {
        let info = ContainerInfo {
            name: name.as_ptr(),
            display_name: display.as_ptr(),
            blob_count: *blob_count,
            total_size: *total_size,
            last_modified: *last_modified,
            needs_sync: false,
        };
        if !callback(&info, context) {
            break;
        }
    }
}

fn cstring(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

static INIT: u8 = 0;
static QUOTA_CALL: u8 = 0;
static DELETE: u8 = 0;
static READ: u8 = 0;
static SUBMIT: u8 = 0;

extern "system" fn initialize_async(
    _: This,
    _user: *const c_void,
    config: *const c_char,
    _sync_on_demand: bool,
    block: *mut AsyncBlock,
) -> HRESULT {
    let saves = runtime::title().saves();
    let result = Provider::open(&saves, text(config).as_deref()).map(|p| xasync::bytes(give(p)));
    started("initialize", "", xasync::finished_with(block, (&raw const INIT).cast(), result))
}
extern "system" fn initialize_result(
    _: This,
    block: *mut AsyncBlock,
    out: *mut *mut Provider,
) -> HRESULT {
    result_taken("initialize", block, xasync::result(block, (&raw const INIT).cast(), out))
}
extern "system" fn close_provider(_: This, provider: *mut Provider) {
    take(provider);
}

extern "system" fn quota_async(
    _: This,
    provider: *const Provider,
    block: *mut AsyncBlock,
) -> HRESULT {
    let result = get(provider)
        .ok_or_else(|| bad_argument("remaining quota", ""))
        .map(|p| xasync::bytes(p.remaining() as i64));
    started("remaining quota", "", xasync::finished_with(block, (&raw const QUOTA_CALL).cast(), result))
}
extern "system" fn quota_result(_: This, block: *mut AsyncBlock, out: *mut i64) -> HRESULT {
    result_taken("remaining quota", block, xasync::result(block, (&raw const QUOTA_CALL).cast(), out))
}

extern "system" fn delete_async(
    _: This,
    provider: *const Provider,
    name: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    let name = text(name);
    let hr = match (get(provider), &name) {
        (Some(p), Some(name)) if valid_container(name) => delete(&p.root, name),
        (Some(_), Some(name)) => bad_name("delete", name),
        _ => bad_argument("delete", ""),
    };
    let name = name.as_deref().unwrap_or("");
    started("delete", name, xasync::finished(block, (&raw const DELETE).cast(), hr))
}
extern "system" fn delete_result(_: This, block: *mut AsyncBlock) -> HRESULT {
    let none = std::ptr::null_mut();
    let hr = xasync::XAsyncGetResult(block, (&raw const DELETE).cast(), 0, none, none.cast());
    result_taken("delete", block, hr)
}

/// Reports the container if it exists; a missing one is no error, the
/// callback just does not run.
extern "system" fn container_info(
    _: This,
    provider: *const Provider,
    name: *const c_char,
    context: *mut c_void,
    callback: Option<ContainerCallback>,
) -> HRESULT {
    let (Some(p), Some(name), Some(callback)) = (get(provider), text(name), callback) else {
        return bad_argument("container info", "");
    };
    if !valid_container(&name) {
        return bad_name("container info", &name);
    }
    report(&p.root, Some(&name), context, callback);
    S_OK
}

extern "system" fn enumerate_containers(
    _: This,
    provider: *const Provider,
    context: *mut c_void,
    callback: Option<ContainerCallback>,
) -> HRESULT {
    let (Some(p), Some(callback)) = (get(provider), callback) else {
        return bad_argument("enumerate containers", "");
    };
    report(&p.root, None, context, callback);
    S_OK
}

/// The container exists once an update to it is submitted.
extern "system" fn create_container(
    _: This,
    provider: *const Provider,
    name: *const c_char,
    out: *mut *mut Container,
) -> HRESULT {
    let (Some(p), Some(name)) = (get(provider), text(name)) else {
        return bad_argument("create container", "");
    };
    if !valid_container(&name) {
        return bad_name("create container", &name);
    }
    written("create container", &name, put(out, give(p.container(&name))))
}
extern "system" fn close_container(_: This, container: *mut Container) {
    take(container);
}

extern "system" fn enumerate_blobs(
    _: This,
    container: *const Container,
    prefix: *const c_char,
    context: *mut c_void,
    callback: Option<BlobCallback>,
) -> HRESULT {
    let (Some(c), Some(callback)) = (get(container), callback) else {
        return bad_argument("enumerate blobs", "");
    };
    let prefix = text(prefix).unwrap_or_default();
    let blobs = {
        let _saves = turn(&c.dir);
        let version = c.now(Instant::now() + READ_PATIENCE, "enumerate blobs");
        version.ok().flatten().map(|v| v.blobs).unwrap_or_default()
    };
    for (name, size) in blobs.into_iter().filter(|(n, _)| n.starts_with(&prefix)) {
        let name = cstring(&name);
        let info = BlobInfo {
            name: name.as_ptr(),
            size: size as u32,
        };
        if !callback(&info, context) {
            break;
        }
    }
    S_OK
}

extern "system" fn read_blobs(
    _: This,
    container: *const Container,
    blob_names: *const *const c_char,
    count: *mut u32,
    size: usize,
    out: *mut u8,
) -> HRESULT {
    let Some(c) = get(container) else {
        return bad_argument("read", "");
    };
    // SAFETY: the title passes its count.
    let wanted = unsafe { count.as_ref() }.copied().unwrap_or(0);
    let mut bytes = Vec::new();
    let is_enough = |blobs: &[(String, Vec<u8>)]| {
        bytes = layout(blobs, out as usize);
        !out.is_null() && size >= bytes.len()
    };
    let blobs = match read_for(c, names(blob_names, wanted), is_enough) {
        Ok(blobs) => blobs,
        Err(hr) => return hr,
    };
    if out.is_null() || size < bytes.len() {
        return BUFFER_TOO_SMALL;
    }
    // SAFETY: the buffer holds `size` bytes, checked above.
    unsafe { out.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    written("read", &c.name, put(count, blobs.len() as u32))
}

/// Read at once; the result holds the layout with pointers relative to the
/// title's buffer, fixed up when the title takes it.
extern "system" fn read_async(
    _: This,
    container: *const Container,
    blob_names: *const *const c_char,
    count: u32,
    block: *mut AsyncBlock,
) -> HRESULT {
    let container = get(container);
    let result = match container {
        Some(c) => read(c, names(blob_names, count)).map(|blobs| layout(&blobs, 0)),
        None => Err(bad_argument("read", "")),
    };
    let name = container.map_or("", |c| c.name.as_str());
    started("read", name, xasync::finished_with(block, (&raw const READ).cast(), result))
}
extern "system" fn read_result(
    _: This,
    block: *mut AsyncBlock,
    size: usize,
    out: *mut u8,
    count: *mut u32,
) -> HRESULT {
    let mut used = 0;
    let hr = xasync::XAsyncGetResult(block, (&raw const READ).cast(), size, out.cast(), &mut used);
    // The documented error for a small buffer; the result stays for a
    // retry with a larger one.
    if hr == xasync::E_NOT_SUFFICIENT_BUFFER {
        return BUFFER_TOO_SMALL;
    }
    if hr < 0 {
        return result_taken("read", block, hr);
    }
    // The first name follows the blob array, so its offset gives the count.
    let blobs = if used == 0 {
        0
    } else {
        // SAFETY: the result holds at least one blob entry.
        unsafe { out.cast::<usize>().read_unaligned() / BLOB }
    };
    for i in 0..blobs {
        for field in [0, 16] {
            // SAFETY: within the blob array just written.
            unsafe {
                let p = out.add(i * BLOB + field).cast::<usize>();
                p.write_unaligned(p.read_unaligned() + out as usize);
            }
        }
    }
    written("read", "", put(count, blobs as u32))
}

extern "system" fn create_update(
    _: This,
    container: *const Container,
    display: *const c_char,
    out: *mut *mut Update,
) -> HRESULT {
    let Some(c) = get(container) else {
        return bad_argument("create update", "");
    };
    let hr = put(
        out,
        give(Update {
            name: c.name.clone(),
            dir: c.dir.clone(),
            display: text(display),
            changes: Vec::new(),
        }),
    );
    written("create update", &c.name, hr)
}
extern "system" fn close_update(_: This, update: *mut Update) {
    take(update);
}

extern "system" fn write_blob(
    _: This,
    update: *mut Update,
    name: *const c_char,
    data: *const u8,
    size: usize,
) -> HRESULT {
    // SAFETY: a handle we gave out; the title does not use it concurrently.
    let (Some(update), Some(name)) = (unsafe { update.as_mut() }, text(name)) else {
        return bad_argument("write blob", "");
    };
    if name.is_empty() || (data.is_null() && size > 0) {
        return bad_argument("write blob", &update.name);
    }
    if let Some(refusal) = too_big(size) {
        return refusal.said("write blob", &update.name);
    }
    let data = if size == 0 {
        Vec::new()
    } else {
        // SAFETY: the title passes `size` bytes.
        unsafe { std::slice::from_raw_parts(data, size) }.to_vec()
    };
    update.changes.push((name, Some(data)));
    S_OK
}

extern "system" fn delete_blob(_: This, update: *mut Update, name: *const c_char) -> HRESULT {
    // SAFETY: as in `write_blob`.
    match (unsafe { update.as_mut() }, text(name)) {
        (Some(update), Some(name)) if !name.is_empty() => {
            update.changes.push((name, None));
            S_OK
        }
        (update, _) => bad_argument("delete blob", update.map_or("", |u| u.name.as_str())),
    }
}

/// Says what a save took, past half a frame at 60 a second: the writes are
/// each flushed to the disk.
fn took(container: &str, spent: std::time::Duration, where_: &'static str) {
    if spent >= std::time::Duration::from_millis(8) {
        tracing::info!(
            container,
            ms = format_args!("{:.1}", spent.as_secs_f64() * 1e3),
            // SAFETY: no arguments; cannot fail.
            thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() },
            "game save: written {where_}"
        );
    }
}

/// `LEONIDA_GAME_SAVE_ASYNC` (off unless turned on; nobody has yet put the title down and loaded
/// what was written so): a save is written on a
/// thread of ours and the title told when it is done, by its callback, as the
/// API has it. The title asks for it from a worker of its own while it holds
/// the lock every question about its saves takes: written before the answer,
/// the save kept that lock for 24 to 55 ms (each file is flushed to the disk),
/// and any thread that asked meanwhile stood there.
fn beside() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_GAME_SAVE_ASYNC");
        tracing::info!(on, "game save: written beside the title's thread that asks for it (LEONIDA_GAME_SAVE_ASYNC)");
        on
    })
}

extern "system" fn submit_async(_: This, update: *const Update, block: *mut AsyncBlock) -> HRESULT {
    submit_from(get(update), block, beside())
}

fn submit_from(update: Option<&Update>, block: *mut AsyncBlock, beside: bool) -> HRESULT {
    let identity = (&raw const SUBMIT).cast();
    let Some(update) = update else {
        return started("submit", "", xasync::finished(block, identity, bad_argument("submit", "")));
    };
    // Its place is asked for here: what the title asks for next comes after it.
    let place = SAVES.ask();
    let number = story::begins(&update.name);
    let titles = std::thread::current().id();
    let write = move |update: &Update, place: Place, where_| {
        place.wait();
        let began = Instant::now();
        // (No thread to be had, it is written on the title's all the same: that one is not kept waiting.)
        let patience = if std::thread::current().id() == titles { TITLES_PATIENCE } else { PATIENCE };
        let hr = update.submit_at(&place, patience);
        story::ends(number, hr);
        took(&update.name, began.elapsed(), where_);
        hr
    };
    if !beside {
        let hr = write(update, place, "on the title's thread that asked for it");
        return started("submit", &update.name, xasync::finished(block, identity, hr));
    }
    // (The title may close its handle as soon as this returns.)
    let own = update.clone();
    let hr = xasync::pending_with(block, identity, move || {
        let hr = write(&own, place, "beside the title's thread that asked for it");
        if hr < 0 { Err(hr) } else { Ok(Vec::new()) }
    });
    started("submit", &update.name, hr)
}
extern "system" fn submit_result(_: This, block: *mut AsyncBlock) -> HRESULT {
    let none = std::ptr::null_mut();
    let hr = xasync::XAsyncGetResult(block, (&raw const SUBMIT).cast(), 0, none, none.cast());
    result_taken("submit", block, hr)
}

static VTABLE: Methods<30> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),         // 0x18 initialize (blocking)
    initialize_async as *const (),     // 0x20
    initialize_result as *const (),    // 0x28
    close_provider as *const (),       // 0x30
    missing::<7> as *const (),         // 0x38 remaining quota (blocking)
    quota_async as *const (),          // 0x40
    quota_result as *const (),         // 0x48
    missing::<10> as *const (),        // 0x50 delete (blocking)
    delete_async as *const (),         // 0x58
    delete_result as *const (),        // 0x60
    container_info as *const (),       // 0x68
    enumerate_containers as *const (), // 0x70
    missing::<15> as *const (),        // 0x78 by name prefix
    create_container as *const (),     // 0x80
    close_container as *const (),      // 0x88
    missing::<18> as *const (),        // 0x90 all blob info
    enumerate_blobs as *const (),      // 0x98 by name prefix
    read_blobs as *const (),           // 0xa0
    read_async as *const (),           // 0xa8
    read_result as *const (),          // 0xb0
    create_update as *const (),        // 0xb8
    close_update as *const (),         // 0xc0
    write_blob as *const (),           // 0xc8
    delete_blob as *const (),          // 0xd0
    missing::<27> as *const (),        // 0xd8 submit (blocking)
    submit_async as *const (),         // 0xe0
    submit_result as *const (),        // 0xe8
]);

#[cfg(test)]
#[test]
fn the_save_hash_is_pinned_to_fnv1a_64() {
    // container_dir names every save folder with this hash: a changed constant
    // would move every save, so its values are pinned.
    assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
}

#[cfg(test)]
fn test_root(tag: &str) -> PathBuf {
    let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("leonida-said-{tag}-{}-{unique}", std::process::id()))
}

/// The refusals said on this thread since the last time.
#[cfg(test)]
fn lines() -> Vec<String> {
    LINES.take()
}

#[cfg(test)]
fn update_of(root: &Path, name: &str, changes: &[(&str, usize)]) -> Update {
    let changes = changes.iter().map(|(n, size)| ((*n).to_owned(), Some(vec![0; *size]))).collect();
    Update { dir: container_dir(root, name), name: name.into(), display: None, changes }
}

/// The line names the call, the container, the code and the reason.
#[cfg(test)]
#[test]
fn a_refusal_names_the_call_the_container_the_code_and_the_reason() {
    let refusal = too_big(MAX_UPDATE + 1).unwrap();
    assert_eq!(
        refusal.line("submit", "slot"),
        "game save: submit failed: container \"slot\", UPDATE_TOO_BIG (0x80830005): \
         the update writes 16777217 bytes, 16777216 at most"
    );
    assert_eq!(too_big(MAX_UPDATE), None);
}

/// A title that retries is said 16 times, then at each power of two. Each
/// call, code and container is counted apart, so the first failure of
/// another one is said; past the most that is counted, none is.
#[cfg(test)]
#[test]
fn a_retried_refusal_does_not_flood_the_log() {
    let mut counts = Counts(Vec::new());
    let said: Vec<usize> = (1..=100).filter(|_| worth_saying(counts.nth("submit", NO_ACCESS, "slot"))).collect();
    let expected: Vec<usize> = (1..=16).chain([32, 64]).collect();
    assert_eq!(said, expected);
    assert_eq!(counts.nth("submit", NO_ACCESS, "other"), Some(1));
    assert_eq!(counts.nth("submit", QUOTA_EXCEEDED, "slot"), Some(1));
    assert_eq!(counts.nth("delete", NO_ACCESS, "slot"), Some(1));
    for n in 4..Counts::MOST {
        assert_eq!(counts.nth("submit", NO_ACCESS, &format!("slot {n}")), Some(1));
    }
    for _ in 0..2 {
        assert_eq!(counts.nth("submit", NO_ACCESS, "one more"), None);
    }
    assert!(!worth_saying(None));
    assert_eq!(counts.nth("submit", NO_ACCESS, "slot"), Some(101));
    assert_eq!(counts.0.len(), Counts::MOST);
}

/// The quota and the host disk keep their codes, and the sizes are said.
#[cfg(test)]
#[test]
fn no_room_says_the_sizes() {
    assert_eq!(no_room(10, 0, QUOTA - 10, Some(10)), None);
    assert_eq!(no_room(11, 1, QUOTA - 10, Some(11)), None);
    let quota = no_room(12, 1, QUOTA - 10, Some(500)).unwrap();
    assert_eq!(quota.code, QUOTA_EXCEEDED);
    assert_eq!(
        quota.reason,
        "the update writes 12 bytes and replaces 1: 268435446 of 268435456 bytes of quota used, \
         free on the disk: 500 bytes"
    );
    let disk = no_room(10, 0, 0, Some(9)).unwrap();
    assert_eq!(disk.code, OUT_OF_LOCAL_STORAGE);
    assert!(disk.reason.ends_with("free on the disk: 9 bytes"), "{}", disk.reason);
    // A disk that cannot be queried counts as full.
    let unknown = no_room(1, 0, 0, None).unwrap();
    assert_eq!(unknown.code, OUT_OF_LOCAL_STORAGE);
    assert!(unknown.reason.ends_with("free on the disk: unknown"), "{}", unknown.reason);
}

/// The quota left is said when it is less than one update may write: the
/// title may not even try to save.
#[cfg(test)]
#[test]
fn a_low_remaining_quota_is_said() {
    assert_eq!(remaining(10, Some(u64::MAX)), QUOTA - 10);
    assert_eq!(remaining(QUOTA + 1, Some(u64::MAX)), 0);
    assert_eq!(remaining(0, Some(7)), 7);
    assert_eq!(remaining(0, None), 0);
    assert_eq!(low_room(QUOTA - MAX_UPDATE as u64, Some(u64::MAX)), None);
    assert!(low_room(QUOTA - MAX_UPDATE as u64 + 1, Some(u64::MAX)).is_some());
    assert_eq!(
        low_room(0, None).unwrap(),
        "game save: 0 bytes left for saves: 0 of 268435456 bytes of quota used, free on the disk: unknown"
    );
}

/// A host error keeps its code and its message, without the folder the
/// saves are in (it names the user of the host).
#[cfg(test)]
#[test]
fn a_host_error_is_said_without_the_folder_of_the_saves() {
    let base = Path::new("base").join("saves");
    let path = base.join("slot").join("v1");
    let error = |kind| at("commit", &path)(std::io::Error::new(kind, "refused by the test"));
    let refusal = Refusal::io(Some(&base), &error(std::io::ErrorKind::PermissionDenied));
    assert_eq!(refusal.code, NO_ACCESS);
    let shown = Path::new("<saves>").join("slot").join("v1");
    assert_eq!(refusal.reason, format!("commit {}: refused by the test", shown.display()));
    let full = Refusal::io(Some(Path::new("")), &error(std::io::ErrorKind::StorageFull));
    assert_eq!(full.code, OUT_OF_LOCAL_STORAGE);
    assert_eq!(full.reason, format!("commit {}: refused by the test", path.display()));
}

#[cfg(test)]
#[test]
fn a_container_whose_name_hashes_alike_is_named() {
    assert_eq!(name_collision("slot", "slot"), None);
    let refusal = name_collision("other", "slot").unwrap();
    assert_eq!(refusal.code, NO_ACCESS);
    assert_eq!(refusal.reason, "its folder holds container \"other\", whose name hashes alike");
}

/// Gives `file` the length `len` without its room on the host disk.
#[cfg(test)]
fn lengthen(file: &Path, len: u64) {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_SPARSE};
    let file = std::fs::OpenOptions::new().write(true).open(file).unwrap();
    let (none, mut returned) = (std::ptr::null_mut(), 0);
    // SAFETY: an open file, no buffers and a valid output.
    let sparse = unsafe {
        DeviceIoControl(file.as_raw_handle().cast(), FSCTL_SET_SPARSE, none, 0, none, 0, &mut returned, none.cast())
    };
    assert_ne!(sparse, 0, "{}", std::io::Error::last_os_error());
    file.set_len(len).unwrap();
}

/// An update refused, in each way, says one line; one that goes through
/// says none.
#[cfg(test)]
#[test]
fn a_refused_update_is_said_once() {
    let root = test_root("submit");
    let submit = |name: &str, changes: &[(&str, usize)]| {
        lines();
        (update_of(&root, name, changes).submit(), lines())
    };
    let saved = submit("slot", &[("a", 1)]);
    let big = submit("slot", &[("a", 9 << 20), ("b", 9 << 20)]);

    // The last version number there is.
    let last = container_dir(&root, "last");
    commit(&last, u64::MAX, "last", "", &[("a", Source::Data(b"data"))]).unwrap();
    let numbers = submit("last", &[("a", 1)]);

    // A file in place of the container's folder.
    std::fs::write(container_dir(&root, "blocked"), b"not a folder").unwrap();
    let blocked = submit("blocked", &[("a", 1)]);

    // The whole quota used by another container.
    lengthen(&last.join(format!("v{}", u64::MAX)).join("0"), QUOTA);
    let quota = submit("slot", &[("b", 5)]);

    let kept = read(&Container { dir: container_dir(&root, "slot"), name: "slot".into() }, None);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(saved, (S_OK, vec![]));
    assert_eq!(kept.unwrap().len(), 1, "no refused update changed the container");
    for ((hr, lines), code, start, reason) in [
        (big, UPDATE_TOO_BIG, "container \"slot\", UPDATE_TOO_BIG", "the update writes 18874368 bytes"),
        (numbers, NO_ACCESS, "container \"last\", NO_ACCESS", "no version number is left"),
        (blocked, NO_ACCESS, "container \"blocked\", NO_ACCESS", "list <saves>"),
        (quota, QUOTA_EXCEEDED, "container \"slot\", QUOTA_EXCEEDED", "writes 5 bytes and replaces 0: 268435457 of"),
    ] {
        assert_eq!(hr, code, "{lines:?}");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with(&format!("game save: submit failed: {start}")), "{lines:?}");
        assert!(lines[0].contains(reason), "{lines:?}");
        assert!(!lines[0].contains(&root.display().to_string()), "{lines:?}");
    }
}

/// A provider, a delete and a read that fail say one line each, with the
/// codes they had; a blob that is not there says none.
#[cfg(test)]
#[test]
fn a_refused_provider_delete_or_read_is_said_once() {
    let root = test_root("host");
    std::fs::create_dir_all(&root).unwrap();
    lines();
    let homeless = (Provider::open(Path::new("saves"), None).err(), lines());
    let file = root.join("file");
    std::fs::write(&file, b"not a folder").unwrap();
    let opened = (Provider::open(&file, None).err(), lines());
    let dir = container_dir(&root, "slot");
    std::fs::write(&dir, b"not a folder").unwrap();
    let deleted = (Some(delete(&root, "slot")), lines());
    let refused = (read(&Container { dir, name: "slot".into() }, None).err(), lines());
    let none = Container { dir: container_dir(&root, "none"), name: "none".into() };
    let absent = (read(&none, None).err(), lines());
    let _ = std::fs::remove_dir_all(&root);
    for ((hr, lines), call, container, reason) in [
        (homeless, "initialize", "", "the title has no folder for saves"),
        (opened, "initialize", "", "create provider folder <saves>"),
        (deleted, "delete", "slot", "list <saves>"),
        (refused, "read", "slot", "list <saves>"),
    ] {
        assert_eq!(hr, Some(NO_ACCESS), "{lines:?}");
        assert_eq!(lines.len(), 1, "{lines:?}");
        let start = format!("game save: {call} failed: container {container:?}, NO_ACCESS (0x80830002): {reason}");
        assert!(lines[0].starts_with(&start), "{lines:?}");
    }
    assert_eq!(absent, (Some(BLOB_NOT_FOUND), vec![]));
}

/// The calls as the title makes them: the ones refused keep their code and
/// are said, normal answers are not.
#[cfg(test)]
#[test]
fn a_refused_call_is_said() {
    use std::ptr::{null, null_mut};
    extern "system" fn each(_: *const ContainerInfo, _: *mut c_void) -> bool {
        true
    }
    let root = test_root("calls");
    let provider = Provider { root: root.clone() };
    let container = provider.container("slot");
    let mut change = update_of(&root, "slot", &[]);
    let (valid, invalid) = (c"slot".as_ptr(), c"not valid.".as_ptr());
    let this = null::<Object>();
    // Without the code's number and the reason.
    let said = |hr: HRESULT| {
        let lines = lines();
        (hr, lines.iter().map(|l| l.split(" (0x").next().unwrap().to_owned()).collect::<Vec<_>>())
    };
    let line = |call: &str, name: &str, code: &str| {
        vec![format!("game save: {call} failed: container {name:?}, {code}")]
    };
    let null_for = |call: &str, name: &str| (E_INVALIDARG, line(call, name, "E_INVALIDARG"));
    let name_for = |call: &str| (INVALID_CONTAINER_NAME, line(call, "not valid.", "INVALID_CONTAINER_NAME"));
    lines();

    assert_eq!(said(container_info(this, &provider, valid, null_mut(), None)), null_for("container info", ""));
    assert_eq!(said(container_info(this, &provider, invalid, null_mut(), Some(each))), name_for("container info"));
    assert_eq!(said(container_info(this, &provider, valid, null_mut(), Some(each))), (S_OK, vec![]));
    assert_eq!(said(enumerate_containers(this, null(), null_mut(), Some(each))), null_for("enumerate containers", ""));
    assert_eq!(said(create_container(this, null(), valid, null_mut())), null_for("create container", ""));
    assert_eq!(said(create_container(this, &provider, invalid, null_mut())), name_for("create container"));
    assert_eq!(said(create_container(this, &provider, valid, null_mut())), null_for("create container", "slot"));
    assert_eq!(said(enumerate_blobs(this, null(), null(), null_mut(), None)), null_for("enumerate blobs", ""));
    assert_eq!(said(read_blobs(this, null(), null(), null_mut(), 0, null_mut())), null_for("read", ""));
    assert_eq!(said(create_update(this, null(), null(), null_mut())), null_for("create update", ""));
    assert_eq!(said(create_update(this, &container, null(), null_mut())), null_for("create update", "slot"));

    let byte = 1_u8;
    assert_eq!(said(write_blob(this, null_mut(), valid, &byte, 1)), null_for("write blob", ""));
    assert_eq!(said(write_blob(this, &mut change, valid, null(), 1)), null_for("write blob", "slot"));
    // Refused for its size, before the data is read.
    assert_eq!(
        said(write_blob(this, &mut change, valid, &byte, MAX_UPDATE + 1)),
        (UPDATE_TOO_BIG, line("write blob", "slot", "UPDATE_TOO_BIG"))
    );
    assert_eq!(said(write_blob(this, &mut change, valid, &byte, 1)), (S_OK, vec![]));
    assert_eq!(said(delete_blob(this, null_mut(), valid)), null_for("delete blob", ""));
    assert_eq!(said(delete_blob(this, &mut change, null())), null_for("delete blob", "slot"));

    // The async calls given no block: their own error, then that they did
    // not start.
    let twice = |call: &str, names: [&str; 2]| {
        (E_INVALIDARG, names.iter().flat_map(|n| line(call, n, "E_INVALIDARG")).collect::<Vec<_>>())
    };
    assert_eq!(said(quota_async(this, null(), null_mut())), twice("remaining quota", ["", ""]));
    assert_eq!(said(delete_async(this, null(), valid, null_mut())), twice("delete", ["", "slot"]));
    assert_eq!(
        said(delete_async(this, &provider, invalid, null_mut())),
        (E_INVALIDARG, [name_for("delete").1, line("delete", "not valid.", "E_INVALIDARG")].concat())
    );
    assert_eq!(said(read_async(this, null(), null(), 0, null_mut())), twice("read", ["", ""]));
    assert_eq!(said(submit_async(this, null(), null_mut())), twice("submit", ["", ""]));

    assert_eq!(said(initialize_result(this, null_mut(), null_mut())), null_for("initialize", ""));
    assert_eq!(said(quota_result(this, null_mut(), null_mut())), null_for("remaining quota", ""));
    assert_eq!(said(delete_result(this, null_mut())), null_for("delete", ""));
    assert_eq!(said(read_result(this, null_mut(), 0, null_mut(), null_mut())), null_for("read", ""));
    assert_eq!(said(submit_result(this, null_mut())), null_for("submit", ""));

    // Not said again: a call still running, one that failed (said when it
    // ran); nor one that went through.
    for status in [E_PENDING, QUOTA_EXCEEDED, S_OK] {
        let internal = [0, status as u32 as usize, 0, 0];
        let mut block = AsyncBlock { queue: null(), context: null_mut(), callback: None, internal };
        assert_eq!(said(submit_result(this, &mut block)), (status, vec![]));
    }
}

/// Places come up in the order they were asked for, whoever waits first, and
/// one given up before its turn holds none back.
#[cfg(test)]
#[test]
fn places_come_up_in_the_order_they_were_asked_for() {
    let turns = Turns { state: Mutex::new(Order { next: 0, now: 0, over: BTreeSet::new() }), moved: Condvar::new() };
    let mut places: Vec<_> = (0..12).map(|_| turns.ask()).collect();
    drop(places.remove(7));
    drop(places.remove(3));
    let came = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for place in places.into_iter().rev() {
            let came = &came;
            s.spawn(move || {
                place.wait();
                came.lock().unwrap().push(place.number);
                std::thread::sleep(std::time::Duration::from_micros(300));
            });
        }
    });
    assert_eq!(came.into_inner().unwrap(), [0, 1, 2, 4, 5, 6, 8, 9, 10, 11]);
    turns.ask().wait();
}

/// The end of the process waits for the save under way, not for one that never ends.
#[cfg(test)]
#[test]
fn the_end_waits_for_the_save_under_way() {
    use std::time::Duration;
    let turns = Turns { state: Mutex::new(Order { next: 0, now: 0, over: BTreeSet::new() }), moved: Condvar::new() };
    assert!(turns.settled(Duration::ZERO), "nothing under way");
    let place = turns.ask();
    assert!(!turns.settled(Duration::from_millis(5)));
    std::thread::scope(|s| {
        s.spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            drop(place);
        });
        assert!(turns.settled(Duration::from_secs(20)));
    });
}

/// Saves asked for one after the other, each handle closed at once and none
/// waited for: every one is told done, by its callback too, and what is read
/// after them is the last.
#[cfg(test)]
#[test]
fn saves_written_beside_are_made_in_order_and_told_done() {
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    extern "system" fn told(block: *mut AsyncBlock) {
        // SAFETY: the test's counter, which outlives its blocks.
        unsafe { &*(*block).context.cast::<AtomicU32>() }.fetch_add(1, SeqCst);
    }
    let root = test_root("beside");
    let count = AtomicU32::new(0);
    let mut blocks: Vec<Box<AsyncBlock>> = (0..12)
        .map(|_| {
            let context = (&raw const count).cast_mut().cast();
            Box::new(AsyncBlock { queue: std::ptr::null(), context, callback: Some(told), internal: [0; 4] })
        })
        .collect();
    for (n, block) in blocks.iter_mut().enumerate() {
        let update = give(Update { changes: vec![("a".into(), Some(vec![n as u8; 200_000]))], ..update_of(&root, "box", &[]) });
        assert_eq!(submit_from(get(update), &raw mut **block, true), S_OK);
        take(update);
    }
    let c = Container { dir: container_dir(&root, "box"), name: "box".into() };
    assert_eq!(read(&c, None).unwrap()[0].1, vec![11; 200_000]);
    for block in &mut blocks {
        assert_eq!(xasync::XAsyncGetStatus(&raw mut **block, true), S_OK);
        assert_eq!(submit_result(std::ptr::null(), &raw mut **block), S_OK);
    }
    let since = std::time::Instant::now();
    while count.load(SeqCst) < 12 && since.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(count.load(SeqCst), 12);
    // One refused is told so, and a block still in use gives its place up.
    let block = &raw mut *blocks[0];
    let update = Update { dir: root.join("box-other").join("deep"), ..update_of(&root, "box", &[("a", MAX_UPDATE + 1)]) };
    assert_eq!(submit_from(Some(&update), block, true), S_OK);
    assert_eq!(xasync::XAsyncGetStatus(block, true), UPDATE_TOO_BIG);
    assert_ne!(submit_from(Some(&update), std::ptr::null_mut(), true), S_OK);
    assert_eq!(read(&c, None).unwrap()[0].1, vec![11; 200_000]);
    std::fs::remove_dir_all(root).unwrap();
}

/// Another program that opens the first file of the `v<N>.new` in `dir` as soon as it is there, sharing it with everybody, and
/// closes it `for_ms` later: when it did; `None` if it came too late for it, the save having been `done` first.
#[cfg(all(test, windows))]
fn opens_what_is_written(
    dir: PathBuf,
    for_ms: u64,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<Option<Instant>> {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::thread::spawn(move || {
        let file = dir.join("v1.new").join("0");
        while !done.load(std::sync::atomic::Ordering::SeqCst) {
            if let Ok(held) = std::fs::File::options().read(true).share_mode(7).open(&file) {
                std::thread::sleep(Duration::from_millis(for_ms));
                drop(held);
                return Some(Instant::now());
            }
            std::thread::yield_now();
        }
        None
    })
}

/// A save whose first file another program holds: what the title is told, and when, and when that program closed the file.
/// (Tried again where the program came too late.)
#[cfg(all(test, windows))]
fn save_with_a_file_held(root: &Path, for_ms: u64, beside: bool) -> (HRESULT, Instant, Instant) {
    for nth in 0..40 {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let update = update_of(&root.join(nth.to_string()), "box", &[("a", 1), ("b", 6 << 20)]);
        let other = opens_what_is_written(update.dir.clone(), for_ms, done.clone());
        let mut block = Box::new(AsyncBlock {
            queue: std::ptr::null(),
            context: std::ptr::null_mut(),
            callback: None,
            internal: [0; 4],
        });
        submit_from(Some(&update), &raw mut *block, beside);
        let status = xasync::XAsyncGetStatus(&raw mut *block, true);
        let ended = Instant::now();
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(closed) = other.join().unwrap() {
            return (status, ended, closed);
        }
    }
    panic!("no save was ever caught as it was written");
}

/// Windows renames no folder with a file open in it: an antivirus that had a look at the new save lost it. It is made all the
/// same, on the title's own thread as on ours, and does not wait for whoever holds it.
#[cfg(all(test, windows))]
#[test]
fn a_file_another_program_holds_for_a_moment_does_not_lose_the_save() {
    let root = test_root("held");
    for beside in [true, false] {
        let (status, ended, closed) = save_with_a_file_held(&root.join(beside.to_string()), 1_500, beside);
        assert_eq!(status, S_OK, "beside: {beside}");
        assert!(ended < closed, "beside: {beside}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// A rename is asked for again only while something holds the folder, and not for ever.
#[cfg(test)]
#[test]
fn a_rename_is_asked_for_again_for_a_while() {
    let root = test_root("rename");
    std::fs::create_dir_all(root.join("there")).unwrap();
    let (from, free, there) = (root.join("from"), root.join("free"), root.join("there"));
    let tries = |to: &Path, patience_ms: u64, os_error: i32, most: u32| {
        let mut asked = 0;
        let made = rename_in_time(&from, to, Duration::from_millis(patience_ms), |_, _| {
            asked += 1;
            if asked > most { Ok(()) } else { Err(std::io::Error::from_raw_os_error(os_error)) }
        });
        (made.map_err(|e| e.raw_os_error().unwrap()), asked)
    };
    for held in [5, 32, 33] {
        assert_eq!(tries(&free, 60_000, held, 3), (Ok(()), 4));
    }
    assert_eq!(tries(&free, 0, 5, 3), (Err(5), 1), "on a thread of the title's");
    assert_eq!(tries(&free, 60_000, 112, 3), (Err(112), 1), "a full disk does not pass");
    assert_eq!(tries(&there, 60_000, 5, 3), (Err(5), 1), "the name is taken: the next number is");
    let began = Instant::now();
    let (made, asked) = tries(&free, 120, 5, u32::MAX);
    assert!(made == Err(5) && asked > 3 && began.elapsed() >= Duration::from_millis(120), "{asked}");
    std::fs::remove_dir_all(root).unwrap();
}

/// The saves of a test's title, as they lie in its folder.
#[cfg(test)]
struct Saves {
    title: PathBuf,
    root: PathBuf,
}

#[cfg(test)]
impl Saves {
    fn new(of: &str) -> Self {
        let title = test_root(of);
        Self { root: title.join("saves").join("user").join("config"), title }
    }

    fn dir(&self, name: &str) -> PathBuf {
        container_dir(&self.root, name)
    }

    /// Saves as the title does, on a thread of ours or on its own.
    fn save_with(&self, name: &str, data: &[u8], patience: Duration) -> HRESULT {
        let changes = vec![("a".to_owned(), Some(data.to_vec()))];
        Update { changes, ..update_of(&self.root, name, &[]) }.submit_at(&saves_lock(), patience)
    }

    fn save(&self, name: &str, data: &[u8]) -> HRESULT {
        self.save_with(name, data, Duration::from_millis(400))
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, HRESULT> {
        read(&Container { dir: self.dir(name), name: name.into() }, None).map(|blobs| blobs[0].1.clone())
    }

    /// The names the title is shown, of all or of `only` one.
    fn shown(&self, only: Option<&str>) -> Vec<String> {
        extern "system" fn note(info: *const ContainerInfo, names: *mut c_void) -> bool {
            // SAFETY: the information being reported, and the list below.
            unsafe { (*names.cast::<Vec<String>>()).push(text((*info).name).unwrap()) };
            true
        }
        let mut names: Vec<String> = Vec::new();
        report(&self.root, only, (&raw mut names).cast(), note);
        names
    }

    /// What was set aside: each folder's name and its first blob.
    fn aside(&self) -> Vec<(String, Vec<u8>)> {
        let mut all: Vec<_> = std::fs::read_dir(self.title.join(ASIDE)).into_iter().flatten().flatten().map(|e| e.path()).collect();
        all.sort();
        let blob = |dir: &Path| {
            let version = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).find(|v| v.is_dir()).unwrap();
            std::fs::read(version.join("0")).unwrap()
        };
        all.iter().map(|dir| (dir.file_name().unwrap().to_string_lossy().into_owned(), blob(dir))).collect()
    }

    fn end(self) {
        std::fs::remove_dir_all(&self.title).unwrap();
    }
}

#[cfg(test)]
impl Drop for Saves {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.title);
    }
}

#[cfg(all(test, windows))]
mod guarantee_tests;

/// A save of which nothing can be read any more is set aside as it is, and the game saves again in its place: it refused
/// every save from there on. The other saves stay.
#[cfg(test)]
#[test]
fn a_damaged_save_is_set_aside_and_does_not_refuse_the_next() {
    let saves = Saves::new("damaged");
    assert_eq!([saves.save("other", b"other"), saves.save("slot", b"first")], [S_OK; 2]);
    let name = saves.dir("slot").file_name().unwrap().to_string_lossy().into_owned();
    for (n, next) in [(1, &b"second"[..]), (2, b"third")] {
        // Its last bytes are gone, and there is no older version.
        let dir = saves.dir("slot");
        std::fs::write(dir.join(format!("v{n}")).join(MANIFEST), b"torn").unwrap();
        assert_eq!(saves.read("slot"), Err(NO_ACCESS));
        assert_eq!((saves.save("slot", next), saves.read("slot")), (S_OK, Ok(next.to_vec())));
        // Its number is above those there were: a program that puts the old one back does not bring it back into the game.
        assert!(dir.join(format!("v{}", n + 1)).is_dir());
    }
    commit(&saves.dir("slot"), 1, "slot", "", &[("a", Source::Data(b"first"))]).unwrap();
    assert_eq!([saves.read("slot"), saves.read("other")], [Ok(b"third".to_vec()), Ok(b"other".to_vec())]);
    let kept = [(format!("{name}.0"), b"first".to_vec()), (format!("{name}.1"), b"second".to_vec())];
    assert_eq!(saves.aside(), kept, "all there was of them is kept");
    assert_eq!(saves.shown(None), ["other", "slot"]);
    // It is the same on the title's own thread.
    std::fs::write(saves.dir("other").join("v1").join(MANIFEST), b"torn").unwrap();
    assert_eq!(saves.save_with("other", b"next", Duration::ZERO), S_OK);
    assert_eq!((saves.aside().len(), &saves.aside()[0].1[..], saves.read("other")), (3, &b"other"[..], Ok(b"next".to_vec())));
    saves.end();
}

/// A program that restores or synchronises the folder fills it file by file: it is looked at again before anything is said
/// of it, and what it holds in the end is the save.
#[cfg(test)]
#[test]
fn a_save_being_put_back_is_not_taken_for_a_damaged_one() {
    let saves = Saves::new("filled");
    let dir = saves.dir("slot");
    commit(&dir, 5, "slot", "", &[("a", Source::Data(b"mine")), ("b", Source::Data(b"kept"))]).unwrap();
    let (manifest, bytes) = (dir.join("v5").join(MANIFEST), std::fs::read(dir.join("v5").join(MANIFEST)).unwrap());
    std::fs::remove_file(&manifest).unwrap();
    // (With its turn: another test's saves are not what is waited for.)
    let place = saves_lock();
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(manifest, bytes).unwrap();
    });
    let changes = vec![("a".to_owned(), Some(b"next".to_vec()))];
    let update = Update { changes, ..update_of(&saves.root, "slot", &[]) };
    assert_eq!(update.submit_at(&place, Duration::from_secs(20)), S_OK);
    drop(place);
    other.join().unwrap();
    let c = Container { dir: dir.clone(), name: "slot".into() };
    let blobs: Vec<Vec<u8>> = read(&c, None).unwrap().into_iter().map(|b| b.1).collect();
    assert_eq!((blobs, saves.aside().len()), (vec![b"next".to_vec(), b"kept".to_vec()], 0));
    saves.end();
}

/// A save of a later build, whole and written in a way this one does not know, is no damaged one: it stays where it is, and
/// no save is made over it.
#[cfg(test)]
#[test]
fn a_save_of_a_later_build_is_left_to_it() {
    let saves = Saves::new("later");
    let version = saves.dir("slot").join("v7");
    std::fs::create_dir_all(&version).unwrap();
    let theirs = [0xFF_u8; 40];
    for (file, data) in [(MANIFEST, &theirs[..]), (MANIFEST_HASH, &fnv1a(&theirs).to_le_bytes()), ("0", b"theirs")] {
        std::fs::write(version.join(file), data).unwrap();
    }
    lines();
    assert_eq!(saves.save("slot", b"mine"), NO_ACCESS);
    assert!(lines()[0].contains("another build's"));
    assert_eq!((std::fs::read(version.join("0")).unwrap(), saves.aside().len()), (b"theirs".to_vec(), 0));
    saves.end();
}

/// A save that cannot be read as the title asks for it is not shown, the title begins a new game and saves in its place: the
/// good one was gone. It is kept beside, and one that is held for a moment only is shown.
#[cfg(all(test, windows))]
#[test]
fn a_save_the_title_was_not_shown_is_never_replaced() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let saves = Saves::new("unseen");
    for name in ["all", "named", "read", "moment", "seen"] {
        commit(&saves.dir(name), 5, name, "", &[("a", Source::Data(format!("the good one: {name}").as_bytes()))]).unwrap();
    }
    let hold = |name: &str, file: &str| {
        std::fs::File::options().read(true).share_mode(0).open(saves.dir(name).join("v5").join(file)).unwrap()
    };
    let held = [hold("all", MANIFEST), hold("named", MANIFEST), hold("read", "0")];
    // (With its turn, as above.)
    let place = saves_lock();
    let for_a_moment = hold("moment", MANIFEST);
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        drop(for_a_moment);
    });
    let mut not_read = 0;
    let read = containers_told(&saves.root, READ_PATIENCE, &mut |_, _| not_read += 1);
    assert_eq!((read.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(), not_read), (vec!["moment", "read", "seen"], 2));
    drop(place);
    other.join().unwrap();
    // The others are waited for once a run.
    let place = saves_lock();
    let began = Instant::now();
    assert_eq!(containers_told(&saves.root, READ_PATIENCE, &mut |_, _| {}).len(), 3);
    assert!(began.elapsed() < READ_PATIENCE / 2);
    drop(place);
    assert_eq!(saves.shown(None), ["moment", "read", "seen"]);
    assert!(saves.shown(Some("named")).is_empty());
    assert_eq!(saves.read("read"), Err(NO_ACCESS));
    drop(held);
    // The new game saves, twice, in each place; and over the one the title was shown.
    for name in ["all", "named", "read", "seen"] {
        for turn in ["first", "second"] {
            assert_eq!(saves.save(name, format!("new game, {turn}").as_bytes()), S_OK);
        }
        assert_eq!(saves.read(name).unwrap(), b"new game, second");
    }
    let kept: Vec<String> = saves.aside().into_iter().map(|(_, blob)| String::from_utf8(blob).unwrap()).collect();
    assert_eq!(kept, ["the good one: all", "the good one: named", "the good one: read"]);
    // Read since, it is the title's to save over.
    assert_eq!((saves.read("moment").unwrap(), saves.save("moment", b"next")), (b"the good one: moment".to_vec(), S_OK));
    assert_eq!(saves.aside().len(), 3);
    saves.end();
}

/// An antivirus holds the first file of the new save, takes it away and lets go. The rename that waited for it went through,
/// the save before was deleted, and the title was told that all is well.
#[cfg(all(test, windows))]
#[test]
fn a_save_that_loses_a_file_does_not_replace_the_one_before() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let saves = Saves::new("amputated");
    assert_eq!(saves.save("slot", b"the good one"), S_OK);
    let dir = saves.dir("slot");
    let blobs = [("a", Source::Data(b"the next one"))];
    let committed = commit_with(&dir, 2, "slot", "", &blobs, |from, to| {
        let file = from.join("0");
        let held = std::fs::File::options().read(true).share_mode(7).open(&file).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            std::fs::remove_file(file).unwrap();
            drop(held);
        });
        rename_in_time(from, to, Duration::from_secs(20), |from, to| std::fs::rename(from, to))
    });
    assert_eq!(committed.map_err(|e| e.kind()), Err(std::io::ErrorKind::PermissionDenied));
    assert!(!dir.join("v2").exists(), "half a save does not stay");
    assert_eq!(saves.read("slot"), Ok(b"the good one".to_vec()));
    // Cut short is not whole either.
    let cut = |from: &Path, to: &Path| std::fs::write(from.join("0"), b"").and_then(|()| std::fs::rename(from, to));
    assert!(commit_with(&dir, 2, "slot", "", &blobs, cut).is_err());
    assert_eq!((saves.read("slot"), saves.save("slot", b"the next one")), (Ok(b"the good one".to_vec()), S_OK));
    assert_eq!(saves.read("slot"), Ok(b"the next one".to_vec()));
    saves.end();
}

/// The player is told to look at the antivirus where the host refused the folder, and only there.
#[cfg(test)]
#[test]
fn the_antivirus_is_blamed_for_what_the_host_refused_alone() {
    use std::io::ErrorKind::{InvalidData, Other, PermissionDenied, StorageFull};
    let host = |kind| Refusal::io(None, &std::io::Error::new(kind, "refused by the test")).to_tell();
    assert_eq!([host(PermissionDenied), host(StorageFull), host(InvalidData)], [PermissionDenied, StorageFull, InvalidData].map(Some));
    assert_eq!(name_collision("other", "slot").unwrap().to_tell(), Some(Other));
    assert_eq!(no_room(10, 0, 0, Some(9)).unwrap().to_tell(), Some(StorageFull));
    assert_eq!(no_room(2, 0, QUOTA, Some(9)).unwrap().to_tell(), None);
}

#[cfg(all(test, windows))]
fn review_hold(file: PathBuf) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::File::options().read(true).share_mode(0).open(file).unwrap()
}

/// (7) The provider is opened while the save is held, and lets go 150 ms after the title asks: it should be waited for.
#[cfg(all(test, windows))]
#[test]
fn review_a_look_without_patience_does_not_use_up_the_patience() {
    let saves = Saves::new("rev-waited");
    commit(&saves.dir("slot"), 5, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    let held = review_hold(saves.dir("slot").join("v5").join(MANIFEST));
    {
        let _place = saves_lock();
        containers(&saves.root); // what Provider::open does
    }
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(held);
    });
    let shown = saves.shown(None);
    other.join().unwrap();
    assert_eq!(shown, ["slot"]);
}

/// (6) The new save is refused (too big here, a full disk as well): the good one should still be in its place at the next start.
#[cfg(all(test, windows))]
#[test]
fn review_a_refused_save_leaves_the_unseen_one_in_its_place() {
    let saves = Saves::new("rev-refused");
    commit(&saves.dir("slot"), 5, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    let held = review_hold(saves.dir("slot").join("v5").join(MANIFEST));
    assert_eq!(saves.read("slot"), Err(NO_ACCESS));
    drop(held);
    let hr = update_of(&saves.root, "slot", &[("a", 9 << 20), ("b", 9 << 20)]).submit_at(&saves_lock(), Duration::from_millis(400));
    assert_eq!(hr, UPDATE_TOO_BIG);
    assert!(saves.dir("slot").join("v5").is_dir(), "set aside for a save that was never made: {:?}", saves.aside());
}

/// (3) Told that there is no save, the title deletes the place before it begins anew.
#[cfg(all(test, windows))]
#[test]
fn review_a_save_the_title_was_not_shown_is_not_deleted() {
    let saves = Saves::new("rev-delete");
    commit(&saves.dir("slot"), 5, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    let held = review_hold(saves.dir("slot").join("v5").join(MANIFEST));
    assert!(saves.shown(None).is_empty());
    drop(held);
    delete(&saves.root, "slot");
    assert!(saves.dir("slot").join("v5").is_dir() || saves.aside().len() == 1, "the good save is gone for good");
}

/// (2) A synchronised folder brings the save after the title was told there is none, and after its first save.
#[cfg(all(test, windows))]
#[test]
fn review_a_save_that_arrives_after_the_first_new_one_is_kept() {
    let saves = Saves::new("rev-late");
    std::fs::create_dir_all(&saves.root).unwrap();
    assert!(saves.shown(None).is_empty());
    assert_eq!(saves.save("slot", b"new game, first"), S_OK);
    commit(&saves.dir("slot"), 37, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    assert_eq!(saves.save("slot", b"new game, second"), S_OK);
    assert!(saves.dir("slot").join("v37").is_dir() || saves.aside().len() == 1, "the good save is gone for good");
}

/// (5) Known to the title, then held as it lists its saves again: an update of one blob should not leave a save without the other.
#[cfg(all(test, windows))]
#[test]
fn review_an_update_of_a_known_save_keeps_its_other_blobs() {
    let saves = Saves::new("rev-partial");
    commit(&saves.dir("slot"), 5, "slot", "", &[("a", Source::Data(b"old")), ("b", Source::Data(b"needed"))]).unwrap();
    assert_eq!(saves.shown(None), ["slot"]);
    let held = review_hold(saves.dir("slot").join("v5").join(MANIFEST));
    assert!(saves.shown(None).is_empty());
    drop(held);
    assert_eq!(saves.save("slot", b"next"), S_OK);
    let c = Container { dir: saves.dir("slot"), name: "slot".into() };
    assert_eq!(read(&c, None).unwrap().len(), 2, "told S_OK, and blob b is not in the save");
}

/// (1) Held for moments all the time: whenever the list the title gets lacks the save, that must be known.
#[cfg(all(test, windows))]
#[test]
fn review_what_is_not_reported_is_known_as_not_shown() {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::sync::atomic::{AtomicBool, Ordering};
    let saves = Saves::new("rev-twice");
    commit(&saves.dir("slot"), 5, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    let (file, done) = (saves.dir("slot").join("v5").join(MANIFEST), std::sync::Arc::new(AtomicBool::new(false)));
    let stop = done.clone();
    let other = std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let held = std::fs::File::options().read(true).share_mode(0).open(&file);
            std::thread::yield_now();
            drop(held);
            for _ in 0..200 { std::hint::spin_loop(); }
        }
    });
    let (began, mut lists, mut missing, mut unknown) = (Instant::now(), 0, 0, 0);
    while began.elapsed() < Duration::from_secs(10) {
        lists += 1;
        if saves.shown(None).is_empty() {
            missing += 1;
            unknown += u32::from(!Told::now().takes_for_empty(&saves.dir("slot")));
        }
    }
    done.store(true, Ordering::SeqCst);
    other.join().unwrap();
    assert_eq!(unknown, 0, "of {lists} lists, {missing} without the save, {unknown} of them taken for shown");
}

/// Control: the same hold as in (7) with no earlier look is waited for.
#[cfg(all(test, windows))]
#[test]
fn review2_control_the_same_hold_is_waited_for() {
    let saves = Saves::new("rev2-control");
    commit(&saves.dir("slot"), 5, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    let held = review_hold(saves.dir("slot").join("v5").join(MANIFEST));
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(held);
    });
    let shown = saves.shown(None);
    other.join().unwrap();
    assert_eq!(shown, ["slot"]);
}

/// (1) As players have it (on the title's thread): the list lacks the save, the title saves anew.
#[cfg(all(test, windows))]
#[test]
fn review2_default_a_save_missing_from_the_list_is_not_replaced() {
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::sync::atomic::{AtomicBool, Ordering};
    let saves = Saves::new("rev2-twice");
    commit(&saves.dir("slot"), 5, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    let (file, done) = (saves.dir("slot").join("v5").join(MANIFEST), std::sync::Arc::new(AtomicBool::new(false)));
    let stop = done.clone();
    let other = std::thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let held = std::fs::File::options().read(true).share_mode(0).open(&file);
            std::thread::yield_now();
            drop(held);
            for _ in 0..200 { std::hint::spin_loop(); }
        }
    });
    let began = Instant::now();
    let mut missing = false;
    while !missing && began.elapsed() < Duration::from_secs(20) {
        // (Its patience is used up: on a busy PC the save was always there in the end.)
        Told::now().wait_no_more(&saves.dir("slot"));
        missing = saves.shown(None).is_empty();
    }
    done.store(true, Ordering::SeqCst);
    other.join().unwrap();
    assert!(missing, "INCONCLUSIVE: the list never lacked it");
    let hr = saves.save_with("slot", b"new game", Duration::ZERO);
    assert!(saves.dir("slot").join("v5").is_dir() || saves.aside().len() == 1, "the good save is gone for good, told {hr:#x}");
}

/// (2) As players have it: a synchronised folder brings the save after the first new one.
#[cfg(all(test, windows))]
#[test]
fn review2_default_a_save_that_arrives_late_is_kept() {
    let saves = Saves::new("rev2-late");
    std::fs::create_dir_all(&saves.root).unwrap();
    assert!(saves.shown(None).is_empty());
    assert_eq!(saves.save_with("slot", b"new game, first", Duration::ZERO), S_OK);
    commit(&saves.dir("slot"), 37, "slot", "", &[("a", Source::Data(b"good"))]).unwrap();
    let hr = saves.save_with("slot", b"new game, second", Duration::ZERO);
    assert!(saves.dir("slot").join("v37").is_dir() || saves.aside().len() == 1, "the good save is gone for good, told {hr:#x}");
}

/// (4) As players have it: known and played, held once as the title lists its saves again; the next saves should be made.
#[cfg(all(test, windows))]
#[test]
fn review2_default_a_known_save_is_still_saved_after_one_missed_list() {
    let saves = Saves::new("rev2-known");
    assert_eq!(saves.save_with("slot", b"mine", Duration::ZERO), S_OK);
    assert_eq!(saves.shown(None), ["slot"]);
    let held = review_hold(saves.dir("slot").join("v1").join(MANIFEST));
    assert!(saves.shown(None).is_empty());
    drop(held);
    let told: Vec<HRESULT> = (0..3).map(|_| saves.save_with("slot", b"next", Duration::ZERO)).collect();
    assert_eq!(told, [S_OK; 3]);
}
