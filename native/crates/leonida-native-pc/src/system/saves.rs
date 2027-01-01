//! The game's saves on disk ("Saves" in docs/PC_SYSTEM.md): slots of named parts, each change a new folder that is there whole or not at all.
//!
//! `<saves>/<player>/<configuration>/<slot>~<hash of its name>/v<n>/` holds `manifest` (the names), `blobs` (how many), `hash` (of the manifest) and the
//! parts as `0`, `1`, … Every version has all of its files to itself. Reading never removes anything.
//!
//! These are the usual engine's files (`crates/leonida-hle/src/modules/xgamesave.rs`), and what is done with them is what it does, so that the player may go from
//! one engine to the other: the version before the newest is called `v<n>.old-<which took its place>`, and what this game did not put there is set aside.
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, c_char, c_void};
use std::io::{Error, ErrorKind, Read as _, Result as Io, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::AcqRel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use windows::Win32::Foundation::{E_INVALIDARG, S_OK};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::{HRESULT, HSTRING};

use leonida_native_core::patience::{Patience, of_windows};

use super::tasks::{self, Block, Outcome, answered, lock, outcome};
use super::{game, put, text, user};

const fn answer(number: u32) -> HRESULT {
    HRESULT(0x8083_0000_u32.wrapping_add(number) as i32)
}
const BAD_NAME: HRESULT = answer(1);
const NO_ACCESS: HRESULT = answer(2);
const DISK_FULL: HRESULT = answer(3);
const TOO_MUCH_AT_ONCE: HRESULT = answer(5);
const OVER_THE_LIMIT: HRESULT = answer(6);
const NO_ROOM_GIVEN: HRESULT = answer(7);
const NO_SUCH_PART: HRESULT = answer(8);

/// What all slots may hold together, and what one update may write.
const LIMIT: u64 = 256 << 20;
const AT_ONCE: usize = 16 << 20;

/// How long one thing the game asks for waits until others let go of a file.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

/// The part the game reads of every save for its list.
const HEADER: &str = "Save Game Header";

const MANIFEST: &str = "manifest";
const COUNT: &str = "blobs";
/// FNV-1a of the manifest: one that was written over keeps its length.
const HASH: &str = "hash";
/// Behind the name of the version before the newest, and behind it which one took its place ([`mark`]).
const OLD: &str = ".old-";
/// Beside `saves`: what of them stood in a new one's way and was not this game's to remove. No engine reads it, and none removes anything there.
const ASIDE: &str = "saves-set-aside";

// ---- In turn -----------------------------------------------------------------------------------------------------------------------------

/// Whoever touches the saves does so in the order it was asked for: a slot read after an update was handed in is read as updated.
struct Line {
    /// Numbers given out, and the one whose turn it is.
    turns: Mutex<(u64, u64)>,
    moved: Condvar,
}
static LINE: Line = Line { turns: Mutex::new((0, 0)), moved: Condvar::new() };

struct Ticket(u64);
struct Turn;

impl Line {
    /// Takes the last turn there will be, and keeps it. Whether it came within that time.
    fn shut(&self, at_most: Duration) -> bool {
        let mut turns = lock(&self.turns);
        let last = turns.0;
        turns.0 += 1;
        let (turns, _) = self.moved.wait_timeout_while(turns, at_most, |turns| turns.1 < last).unwrap_or_else(|e| e.into_inner());
        turns.1 >= last
    }
}

fn ticket() -> Ticket {
    let mut turns = lock(&LINE.turns);
    turns.0 += 1;
    Ticket(turns.0 - 1)
}

fn turn() -> Turn {
    ticket().come()
}

impl Ticket {
    fn come(self) -> Turn {
        let _turns = LINE.moved.wait_while(lock(&LINE.turns), |turns| turns.1 != self.0).unwrap_or_else(|e| e.into_inner());
        Turn
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        lock(&LINE.turns).1 += 1;
        LINE.moved.notify_all();
    }
}

/// What was handed in goes to disk, for as long as that may take. Says whether all of it did.
#[cfg(test)]
fn settle(at_most: Duration) -> bool {
    let turns = lock(&LINE.turns);
    let last = turns.0;
    let until = Instant::now() + at_most;
    let (turns, _) = LINE
        .moved
        .wait_timeout_while(turns, until - Instant::now(), |turns| turns.1 < last)
        .unwrap_or_else(|e| e.into_inner());
    turns.1 >= last
}

/// Copies all of the player's saves to the folder `to`, which is made if there is one, while none is written: how many files.
pub fn copy_to(to: &Path) -> Io<usize> {
    let _turn = turn();
    copied(&game().saves, to)
}

fn copied(from: &Path, to: &Path) -> Io<usize> {
    if !from.is_dir() {
        return Ok(0);
    }
    std::fs::create_dir_all(to)?;
    let mut files = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (at, to) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            files += copied(&at, &to)?;
        } else {
            std::fs::copy(&at, &to)?;
            files += 1;
        }
    }
    Ok(files)
}

/// Right before the process ends: what was handed in goes to disk, for as long as that may take (says whether all of it did), and nothing is written any more behind it: none that the game still asks for is cut in the middle. (Even then
/// the version before it would count, as a new one has its place only once it is whole.)
pub(super) fn shut(at_most: Duration) -> bool {
    static CLOSED: AtomicBool = AtomicBool::new(false);
    // (Whoever ends the game a second time, as a crash meanwhile does, finds it closed.)
    CLOSED.swap(true, AcqRel) || LINE.shut(at_most)
}

// ---- On disk -----------------------------------------------------------------------------------------------------------------------------

/// Letters, digits, `-` and `_` stay; every other byte becomes `%XX`. (Never a dot, never a separator.)
fn safe(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325_u64, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x100_0000_01B3))
}

/// A slot's folder: what can be read of its name, and FNV-1a of all of it.
fn slot_folder(root: &Path, name: &str) -> PathBuf {
    let hash = fnv1a(name.as_bytes());
    let mut readable = safe(name);
    readable.truncate(100);
    root.join(format!("{readable}~{hash:016x}"))
}

fn is_slot_folder(file: &str) -> bool {
    file.rsplit_once('~').is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The number of a version's folder; of the one before the newest also which one took its place.
fn version(file: &str) -> Option<(u64, Option<u64>)> {
    let (plain, next) = file.split_once(OLD).map_or((file, None), |(plain, next)| (plain, Some(next)));
    let digits = plain.strip_prefix('v')?;
    let number = (!digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok())??;
    let mark = |next: &str| (next.len() == 16).then(|| u64::from_str_radix(next, 16).ok())?;
    Some((number, next.map(|next| mark(next).ok_or(())).transpose().ok()?))
}

/// What tells a version from another one with its number, another PC's say: when its manifest was written.
fn mark(number: u64, folder: &Path) -> u64 {
    use std::os::windows::fs::MetadataExt as _;
    let written = std::fs::metadata(folder.join(MANIFEST)).map_or(0, |meta| meta.last_write_time());
    fnv1a(&[number, written].map(u64::to_le_bytes).concat())
}

/// The slot's name, the one to show, then those of its parts, each behind its length.
fn manifest<'a>(name: &'a str, shown: &'a str, parts: impl Iterator<Item = &'a str>) -> Vec<u8> {
    let mut out = Vec::new();
    for name in [name, shown].into_iter().chain(parts) {
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
    }
    out
}

fn names_in(mut manifest: &[u8]) -> Option<Vec<String>> {
    let mut names = Vec::new();
    while !manifest.is_empty() {
        let (len, rest) = manifest.split_first_chunk::<4>()?;
        let (name, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        names.push(String::from_utf8(name.to_vec()).ok()?);
        manifest = rest;
    }
    (names.len() >= 2).then_some(names)
}

/// A slot as it was last written whole.
#[derive(Debug)]
struct Saved {
    folder: PathBuf,
    number: u64,
    /// The highest number a version of it bears, whole or not.
    highest: u64,
    name: String,
    shown: String,
    /// The parts' names and sizes.
    parts: Vec<(String, u64)>,
}

impl Saved {
    fn bytes(&self) -> u64 {
        self.parts.iter().map(|(_, size)| size).sum()
    }
}

/// A file or folder itself: something that leads elsewhere is not a save's. (A file OneDrive looks after is marked as well, but it is itself.)
fn itself(path: &Path) -> Io<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => Err(Error::other(format!("{} leads elsewhere", path.display()))),
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn record(path: &Path) -> Io<Option<Vec<u8>>> {
    Ok(match itself(path)? {
        Some(meta) if meta.is_file() => Some(std::fs::read(path)?),
        _ => None,
    })
}

/// A version's names and sizes, if all of it is there.
fn whole(folder: &Path) -> Io<Option<Saved>> {
    if !itself(folder)?.is_some_and(|meta| meta.is_dir()) {
        return Ok(None);
    }
    let Some(manifest) = record(&folder.join(MANIFEST))? else { return Ok(None) };
    let hash = record(&folder.join(HASH))?;
    let hashed = hash.as_deref() == Some(&fnv1a(&manifest).to_le_bytes()[..]);
    let Some(mut names) = names_in(&manifest) else {
        // (Whole, and written in a way of a later version of ours: nobody writes over it.)
        return if hashed { Err(Error::new(ErrorKind::Unsupported, format!("{} is of a later version", folder.display()))) } else { Ok(None) };
    };
    if hash.is_some() && !hashed {
        return Ok(None);
    }
    let parts = names.split_off(2);
    // (A manifest cut off between two names reads well; the oldest saves have no count.)
    if record(&folder.join(COUNT))?.is_some_and(|count| count != (parts.len() as u32).to_le_bytes()) {
        return Ok(None);
    }
    let (Some(shown), Some(name)) = (names.pop(), names.pop()) else { return Ok(None) };
    let of = slot_folder(Path::new(""), &name);
    if folder.parent().and_then(Path::file_name).zip(of.file_name()).is_none_or(|(is, should)| !is.eq_ignore_ascii_case(should)) {
        return Ok(None);
    }
    let mut sized = Vec::with_capacity(parts.len());
    for (n, part) in parts.into_iter().enumerate() {
        match itself(&folder.join(n.to_string()))? {
            Some(meta) if meta.is_file() => sized.push((part, meta.len())),
            _ => return Ok(None),
        }
    }
    Ok(Some(Saved { folder: folder.to_owned(), number: 0, highest: 0, name, shown, parts: sized }))
}

/// A version's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    folder: PathBuf,
    number: u64,
    /// Which one took its place, where it is the one before the newest.
    next: Option<u64>,
}

/// The versions in a slot's folder, the newest first, and behind them those that others took the place of.
fn versions(slot: &Path) -> Io<Vec<Version>> {
    let mut found = Vec::new();
    match std::fs::read_dir(slot) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                found.extend(version(&entry.file_name().to_string_lossy()).map(|(number, next)| Version { folder: entry.path(), number, next }));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    found.sort_unstable_by_key(|v| (v.next.is_some(), std::cmp::Reverse(v.number)));
    Ok(found)
}

/// The newest version that is whole. An error if there are versions and none is (`InvalidData`): nobody may take the slot for empty then.
fn latest(slot: &Path) -> Io<Option<Saved>> {
    let versions = versions(slot)?;
    let highest = versions.iter().map(|v| v.number).max().unwrap_or(0);
    for version in &versions {
        if let Some(saved) = whole(&version.folder)? {
            return Ok(Some(Saved { number: version.number, highest, ..saved }));
        }
    }
    if versions.is_empty() { Ok(None) } else { Err(Error::new(ErrorKind::InvalidData, "none of its versions is whole")) }
}

/// The folders of all slots.
fn folders(root: &Path) -> Io<Vec<PathBuf>> {
    match std::fs::read_dir(root) {
        Ok(entries) => {
            let mut all = Vec::new();
            for entry in entries {
                let entry = entry?;
                if is_slot_folder(&entry.file_name().to_string_lossy()) {
                    all.push(entry.path());
                }
            }
            Ok(all)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Every slot that has something in it, by name.
///
/// Whoever gets a list without a slot takes it for empty, and the game offers to save there. So it is an error at first when Windows keeps a slot from
/// being looked at. But the game asks for this list before all it does with saves, and one slot on a bad place of the disk must not take the others
/// along: `known` has those there was an error for already, and they are left out until all of them can be read. ([`write`] does not write to one it
/// cannot look at all the same.)
fn slots(root: &Path, patience: &Patience, known: &Mutex<BTreeSet<PathBuf>>) -> Io<Vec<Saved>> {
    let (mut found, mut first) = (Vec::new(), None);
    for slot in patience.with(|| folders(root))? {
        let left_out = lock(known).contains(&slot);
        let look = || latest(&slot);
        match if left_out { look().and_then(readable) } else { patience.with(look) } {
            Ok(saved) => {
                if left_out {
                    lock(known).remove(&slot);
                }
                found.extend(saved);
            }
            Err(e) => {
                tracing::warn!("saves: {}: {e}", slot.display());
                tell("notice.save.unread", &slot);
                if of_windows(&e) && !left_out {
                    lock(known).insert(slot);
                    first = first.or(Some(e));
                }
            }
        }
    }
    // (Behind all of them: ten with the same trouble are one error.)
    if let Some(e) = first {
        return Err(e);
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// (A look at a slot reads its names, and only asks how large its parts are.)
fn readable(saved: Option<Saved>) -> Io<Option<Saved>> {
    let parts = saved.iter().flat_map(|saved| (0..saved.parts.len()).map(|n| saved.folder.join(n.to_string())));
    parts.map(|part| std::fs::read(part).map(drop)).collect::<Io<()>>()?;
    Ok(saved)
}

/// Those that could not be looked at, or of which the game could not have a part.
static OUT_OF_REACH: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// How many bytes all slots have together that can be looked at now.
fn used(root: &Path) -> u64 {
    let all = folders(root).unwrap_or_default();
    all.iter().filter_map(|slot| latest(slot).ok()?).map(|saved| saved.bytes()).sum()
}

/// The player is told of a save, once a run for each thing there is to tell, in the usual engine's words (`crates/leonida-gpu/src/disk.rs`): the game says that
/// it could not save, and not why, or nothing at all.
fn tell(key: &'static str, at: &Path) {
    static TOLD: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    if !cfg!(test) && lock(&TOLD).insert(key) {
        crate::panels::lasting_notice(leonida_native_usual::words(key), at.display().to_string());
    }
}

fn failed(what: &str, e: &Error) -> HRESULT {
    tracing::warn!("saves: {what}: {e}");
    if e.kind() == ErrorKind::StorageFull { DISK_FULL } else { NO_ACCESS }
}

pub(crate) fn free_on_disk(folder: &Path) -> u64 {
    let mut free = u64::MAX;
    // SAFETY: a path and a place of our own.
    if let Err(e) = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) } {
        tracing::warn!("the room left on {} is not known: {e}", folder.display());
        return u64::MAX;
    }
    free
}

/// Whether the disk of a folder has room for what is kept only to save time. The last of it belongs to the saves, and to Windows.
pub(crate) fn roomy(folder: &Path) -> bool {
    lacking(free_on_disk(folder)) == 0
}

/// So many bytes are to be freed before a disk with `free` of them has that room.
pub(crate) fn lacking(free: u64) -> u64 {
    const STAYS: u64 = 4 << 30;
    STAYS.saturating_sub(free)
}

fn room_left(root: &Path) -> u64 {
    LIMIT.saturating_sub(used(root)).min(free_on_disk(root))
}

/// A change to a slot: parts with what they hold from now on, or that they go.
type Changes = Vec<(String, Option<Vec<u8>>)>;

enum Part<'a> {
    New(&'a [u8]),
    Kept(PathBuf),
}

/// Versions another one took the place of, which somebody else held just then: they go with a later save.
static LEFT: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// For each slot, the version this run's game goes on from: number and [`mark`] of the one it wrote or read last (none: it took the slot away), and whether
/// that one came behind its back (`told.rs` of the usual engine).
type Own = (Option<(u64, u64)>, bool);
static OWN: Mutex<BTreeMap<PathBuf, Own>> = Mutex::new(BTreeMap::new());

/// That version, or the one before it where it is gone or damaged, if whole. But not that one where there is a whole one (`newest`) with a higher number than
/// it, which may hold more. None also where one of its number has another date: that is it, touched by somebody, or another PC's.
fn gone_on(slot: &Path, (number, own): (u64, u64), newest: u64) -> Io<Option<Saved>> {
    let all = versions(slot)?;
    let is_own = |v: &&Version| mark(v.number, &v.folder) == own;
    if all.iter().any(|v| v.number == number && !is_own(&v)) {
        return Ok(None);
    }
    for version in all.iter().filter(is_own).chain(all.iter().filter(|v| v.next == Some(own) && newest <= v.number)) {
        if let Some(saved) = whole(&version.folder)? {
            return Ok(Some(Saved { number: version.number, ..saved }));
        }
    }
    Ok(None)
}

/// The game has read this version.
fn seen(slot: &Path, saved: &Saved) {
    let read = mark(saved.number, &saved.folder);
    let next = saved.folder.file_name().and_then(|name| version(&name.to_string_lossy())?.1);
    let mut own = lock(&OWN);
    let held = own.get(slot).map(|&(own, _)| own.map(|(_, mark)| mark));
    // (The one before its own is read where its own is damaged: it still goes on from that.)
    if held.is_none_or(|own| own != Some(read) && (next.is_none() || next != own)) {
        own.insert(slot.to_owned(), (Some((saved.number, read)), held.is_some()));
    }
}

/// Writes a slot's next version beside the one there is, then puts it in its place.
fn write(root: &Path, name: &str, shown: Option<&str>, changes: &Changes) -> Result<(), HRESULT> {
    let (slot, patience) = (slot_folder(root, name), Patience::of(PATIENCE));
    let (before, highest) = match patience.with(|| latest(&slot)) {
        Ok(before) => {
            let highest = before.as_ref().map_or(0, |before| before.highest);
            (before, highest)
        }
        // (Or the slot could never be saved to again.)
        Err(e) if e.kind() == ErrorKind::InvalidData => (None, set_aside(&slot, &patience).map_err(|e| failed(name, &e))?),
        Err(e) => return Err(failed(name, &e)),
    };
    // Not the newest there is, but what the game goes on from. Where that is not the newest, is gone, or came behind its back, nothing is removed.
    let held = lock(&OWN).get(&slot).copied();
    let (before, late) = match (before, held) {
        (Some(newest), Some((own, late))) => match own.map_or(Ok(None), |own| patience.with(|| gone_on(&slot, own, newest.number))).map_err(|e| failed(name, &e))? {
            Some(own) => {
                let late = late || own.folder != newest.folder;
                (Some(own), late)
            }
            None => (Some(newest), true),
        },
        (before, _) => (before, false),
    };
    if before.as_ref().is_some_and(|before| before.name != name) {
        return Err(NO_ACCESS);
    }
    let mut parts: Vec<(&str, Part)> = Vec::new();
    let mut goes = 0;
    for (n, (part, size)) in before.iter().flat_map(|before| before.parts.iter().enumerate().map(move |(n, part)| (before.folder.join(n.to_string()), part))) {
        if changes.iter().any(|(changed, _)| changed == part) {
            goes += size;
        } else {
            parts.push((part, Part::Kept(n)));
        }
    }
    // (The last word on a part counts.)
    for (at, (part, now)) in changes.iter().enumerate() {
        if let Some(now) = now
            && !changes[at + 1..].iter().any(|(later, _)| later == part)
        {
            parts.push((part, Part::New(now)));
        }
    }
    parts.sort_by(|a, b| a.0.cmp(b.0));
    let written: usize = parts.iter().map(|(_, part)| if let Part::New(now) = part { now.len() } else { 0 }).sum();
    if written > AT_ONCE {
        return Err(TOO_MUCH_AT_ONCE);
    }
    if written as u64 > LIMIT.saturating_sub(used(root)) + goes {
        return Err(OVER_THE_LIMIT);
    }
    // (What stays is written again, too: a version shares no file with another.)
    let stays: u64 = before.iter().flat_map(|before| &before.parts).filter(|(part, _)| parts.iter().any(|(kept, is)| kept == part && matches!(is, Part::Kept(_)))).map(|(_, size)| size).sum();
    if written as u64 + stays > free_on_disk(root) {
        return Err(DISK_FULL);
    }
    let mut number = highest.checked_add(1).ok_or(NO_ACCESS)?;
    let shown = shown.or(before.as_ref().map(|before| &*before.shown)).unwrap_or("");
    // (A version somebody just put there is stepped over.)
    while let Err(e) = commit(&slot, number, name, shown, &parts, &patience) {
        if e.kind() != ErrorKind::AlreadyExists || number >= highest.saturating_add(16) {
            return Err(failed(name, &e));
        }
        number += 1;
    }
    put_away(&slot, before.as_ref().filter(|_| !late), number);
    lock(&OWN).insert(slot.clone(), (Some((number, mark(number, &slot.join(format!("v{number}"))))), false));
    Ok(())
}

/// Once version `made` is whole on the disk: the one the game went on from is kept as the one before it, until the next save; the one before that goes; what
/// else is there (damaged, another PC's in a folder that is synchronised) is set aside as it is.
fn put_away(slot: &Path, before: Option<&Saved>, made: u64) {
    let (old, made_mark) = (before.map(|before| mark(before.number, &before.folder)), mark(made, &slot.join(format!("v{made}"))));
    for entry in std::fs::read_dir(slot).into_iter().flatten().flatten() {
        // (What a save that came to no end was writing.)
        if entry.file_name().to_string_lossy().strip_suffix(".new").and_then(version).is_some() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let mut kept = before.is_none();
    // (The newest first: the one that is kept comes before those that go.)
    for version in versions(slot).unwrap_or_default().into_iter().filter(|v| v.next.is_some() || v.number != made) {
        if before.is_some_and(|before| before.folder == version.folder) {
            let to = slot.join(format!("v{}{OLD}{made_mark:016x}", version.number));
            kept = version.folder == to || std::fs::rename(&version.folder, &to).is_ok();
            if !kept {
                lock(&LEFT).insert(version.folder);
            }
        } else if version.next.is_some() && version.next == old || before.is_some() && lock(&LEFT).contains(&version.folder) {
            if !kept || std::fs::remove_dir_all(&version.folder).is_err() {
                lock(&LEFT).insert(version.folder);
            } else {
                lock(&LEFT).remove(&version.folder);
            }
        } else {
            // (Nor does it go with a later save.)
            lock(&LEFT).remove(&version.folder);
            if let Err(e) = out_of_the_way(slot, &version.folder) {
                tracing::warn!("saves: {} is not this game's to replace and stays: {e}", version.folder.display());
            }
        }
    }
}

/// Moves a version that is not this game's to [`ASIDE`]. Nobody removes it there.
fn out_of_the_way(slot: &Path, version: &Path) -> Io<()> {
    let saves = slot.ancestors().find(|at| at.file_name().is_some_and(|name| name.eq_ignore_ascii_case("saves"))).ok_or_else(|| Error::other("there is no folder for it"))?;
    let (of, name) = (slot.file_name().unwrap_or_default().to_string_lossy(), version.file_name().unwrap_or_default());
    let aside = saves.with_file_name(ASIDE);
    // (Without the number at its end it is a slot's folder again.)
    let to = (0..=u16::MAX).map(|n| aside.join(format!("{of}.{n}"))).find(|to| !to.join(name).exists());
    let to = to.ok_or_else(|| Error::other("there are too many"))?;
    std::fs::create_dir_all(&to)?;
    std::fs::rename(version, to.join(name))?;
    tracing::warn!("saves: {} was not this game's to replace, and is kept in {}", version.display(), to.display());
    tell("notice.save.aside", &to);
    Ok(())
}

/// Puts the versions of a slot out of the way when none of them is whole. Nobody deletes them: somebody may still make something of them. The highest
/// number among them.
fn set_aside(slot: &Path, patience: &Patience) -> Io<u64> {
    let all = versions(slot)?;
    for version in &all {
        let mut broken = version.folder.clone().into_os_string();
        broken.push(".broken");
        patience.with(|| std::fs::rename(&version.folder, &broken))?;
    }
    tracing::warn!("saves: {}: none of its {} versions is whole: they are set aside, and it begins anew", slot.display(), all.len());
    tell("notice.save.aside", slot);
    Ok(all.iter().map(|v| v.number).max().unwrap_or(0))
}

/// Gives a version its place without the rename of its folder, which Windows refuses as long as anybody has a file in it open: every file, which is on the
/// disk already, gets a second name there, the manifest last. Until that one is there nobody takes the folder for a version.
fn publish(made: &Path, version: &Path, files: &[String]) -> Io<()> {
    std::fs::create_dir(version)?;
    let again = |file: &String| {
        let (from, to) = (made.join(file), version.join(file));
        // (Not every disk has second names.)
        std::fs::hard_link(&from, &to).or_else(|_| {
            std::fs::copy(&from, &to)?;
            std::fs::File::options().write(true).open(&to)?.sync_all()
        })
    };
    files.iter().try_for_each(again).inspect_err(|_| drop(std::fs::remove_dir_all(version)))
}

fn commit(slot: &Path, number: u64, name: &str, shown: &str, parts: &[(&str, Part)], patience: &Patience) -> Io<()> {
    let made = slot.join(format!("v{number}.new"));
    patience.with(|| {
        if itself(&made)?.is_some() {
            std::fs::remove_dir_all(&made)?;
        }
        std::fs::create_dir_all(&made)
    })?;
    let write = |file: &str, bytes: &[u8]| {
        let mut file = std::fs::File::create(made.join(file))?;
        file.write_all(bytes)?;
        file.sync_all()
    };
    for (n, (_, part)) in parts.iter().enumerate() {
        let n = n.to_string();
        patience.with(|| match part {
            Part::New(bytes) => write(&n, bytes),
            Part::Kept(from) => write(&n, &std::fs::read(from)?),
        })?;
    }
    patience.with(|| write(COUNT, &(parts.len() as u32).to_le_bytes()))?;
    let manifest = manifest(name, shown, parts.iter().map(|(part, _)| *part));
    patience.with(|| write(HASH, &fnv1a(&manifest).to_le_bytes()))?;
    patience.with(|| write(MANIFEST, &manifest))?;
    let version = slot.join(format!("v{number}"));
    if itself(&version)?.is_some() {
        let _ = std::fs::remove_dir_all(&made);
        return Err(Error::new(ErrorKind::AlreadyExists, format!("{} is there already", version.display())));
    }
    if let Err(e) = std::fs::rename(&made, &version) {
        // (Refused, shared or locked: somebody looks into a file that is a moment old. No save waits for that.)
        if !matches!(e.raw_os_error(), Some(5 | 32 | 33)) {
            return Err(e);
        }
        let files: Vec<_> = (0..parts.len()).map(|n| n.to_string()).chain([COUNT, HASH, MANIFEST].map(str::to_owned)).collect();
        publish(&made, &version, &files)?;
        tracing::info!("saves: somebody looks into {}: it is made all the same", version.display());
        let _ = std::fs::remove_dir_all(&made);
    }
    // (Before anything older goes.)
    let there = patience.with(|| whole(&version))?.is_some_and(|there| there.parts.len() == parts.len());
    if there { Ok(()) } else { Err(Error::other("what was written is not there as a whole")) }
}

/// A slot goes at once under another name, then for good.
fn remove(root: &Path, name: &str) -> Result<(), HRESULT> {
    let slot = slot_folder(root, name);
    let gone = slot.with_extension("gone");
    let moved = Patience::of(PATIENCE).with(|| {
        let _ = std::fs::remove_dir_all(&gone);
        std::fs::rename(&slot, &gone)
    });
    match moved {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&gone);
            // (What a program that synchronises folders brings back is not the game's own.)
            lock(&OWN).insert(slot, (None, false));
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(failed(name, &e)),
    }
}

/// Parts of a slot with what they hold: those asked for, in that order, or all.
fn read(root: &Path, name: &str, wanted: Option<Vec<String>>) -> Result<Vec<(String, Vec<u8>)>, HRESULT> {
    let (slot, patience) = (slot_folder(root, name), Patience::of(PATIENCE));
    // (The game reads a part of every slot for its list, and gives the list up if it cannot.)
    let failed = |e: Error| {
        if of_windows(&e) {
            lock(&OUT_OF_REACH).insert(slot.clone());
        }
        failed(name, &e)
    };
    let saved = patience.with(|| latest(&slot)).map_err(&failed)?.ok_or(NO_SUCH_PART)?;
    let wanted: Vec<usize> = match wanted {
        None => (0..saved.parts.len()).collect(),
        Some(names) => {
            let place = |name: &String| saved.parts.iter().position(|(part, _)| part == name);
            names.iter().map(place).collect::<Option<_>>().ok_or(NO_SUCH_PART)?
        }
    };
    let read = |n: usize| {
        let (part, size) = &saved.parts[n];
        let mut bytes = Vec::with_capacity(*size as usize + 1);
        std::fs::File::open(saved.folder.join(n.to_string()))?.take(size + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != *size {
            return Err(Error::new(ErrorKind::InvalidData, "a part changed while it was read"));
        }
        Ok((part.clone(), bytes))
    };
    let parts = wanted.into_iter().map(|n| patience.with(|| read(n))).collect::<Io<_>>().map_err(failed)?;
    seen(&slot, &saved);
    Ok(parts)
}

// ---- As the game asks for it -------------------------------------------------------------------------------------------------------------

/// The saves of a player and a configuration, one slot of them, and changes to it.
pub(super) struct Store {
    root: PathBuf,
}
pub(super) struct Slot {
    root: PathBuf,
    name: String,
}
#[derive(Clone)]
pub(super) struct Update {
    root: PathBuf,
    name: String,
    shown: Option<String>,
    changes: Changes,
}

#[repr(C)]
pub(super) struct SlotInfo {
    name: *const c_char,
    shown: *const c_char,
    parts: u32,
    bytes: u64,
    /// Seconds since 1970.
    changed: i64,
    elsewhere_newer: bool,
}
#[repr(C)]
pub(super) struct PartInfo {
    name: *const c_char,
    bytes: u32,
}
/// A part as it is read: behind all of them stand their names and contents.
#[repr(C)]
struct PartRead {
    name: usize,
    bytes: u32,
    data: usize,
}

type OfSlot = extern "system" fn(*const SlotInfo, *mut c_void) -> bool;
type OfPart = extern "system" fn(*const PartInfo, *mut c_void) -> bool;

fn give<T>(value: T) -> usize {
    Box::into_raw(Box::new(value)) as usize
}

/// # Safety
/// `handle` is nothing or one of [`give`]'s that has not been closed.
unsafe fn held<'a, T>(handle: *const T) -> Result<&'a T, HRESULT> {
    // SAFETY: by contract.
    unsafe { handle.as_ref() }.ok_or(E_INVALIDARG)
}

/// # Safety
/// As for [`held`]; nobody uses it any more.
unsafe fn close<T>(handle: *mut T) {
    if !handle.is_null() {
        // SAFETY: by contract.
        drop(unsafe { Box::from_raw(handle) });
    }
}

fn c_string(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// `folder/folder/file` of letters, digits and a few signs.
fn slot_name(name: *const c_char) -> Result<String, HRESULT> {
    let name = text(name).ok_or(E_INVALIDARG)?;
    let (folders, file) = name.rsplit_once('/').unwrap_or(("", &name));
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let good = name.len() <= 256
        && folders.bytes().all(|b| plain(b) || b == b'/')
        && !file.is_empty()
        && !file.ends_with('.')
        && !file.contains("..")
        && file.bytes().all(|b| plain(b) || b == b'.' || b == b'-');
    if good { Ok(name) } else { Err(BAD_NAME) }
}

pub(super) extern "system" fn open_async(_user: usize, configuration: *const c_char, _on_demand: bool, block: *mut Block) -> HRESULT {
    let open = || {
        let configuration = text(configuration).filter(|name| !name.is_empty()).unwrap_or_else(|| "default".into());
        let root = game().saves.join(format!("{:016X}", user::ID)).join(safe(&configuration));
        let patience = Patience::of(PATIENCE);
        patience.with(|| std::fs::create_dir_all(&root)).map_err(|e| failed(&configuration, &e))?;
        let _turn = turn();
        for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.strip_suffix(".gone").is_some_and(is_slot_folder) {
                // The rest of a slot that was removed.
                let _ = std::fs::remove_dir_all(entry.path());
            } else if !is_slot_folder(&file) {
                tracing::warn!("saves: {file} is no slot of ours and is left alone");
            }
        }
        let slots = folders(&root).map_or(0, |all| all.len());
        tracing::info!("saves: {slots} slots, {} bytes, in {}", used(&root), root.display());
        Ok(Outcome::of(give(Store { root })))
    };
    answered(block, open())
}

/// What came out of a call that gives a handle.
pub(super) extern "system" fn opened(block: *mut Block, out: *mut usize) -> HRESULT {
    outcome(block).map_or_else(|e| e, |store: usize| put(out, store))
}

pub(super) extern "system" fn close_store(store: *mut Store) {
    // SAFETY: the game's handle, given back.
    unsafe { close(store) }
}
pub(super) extern "system" fn close_slot(slot: *mut Slot) {
    // SAFETY: as above.
    unsafe { close(slot) }
}
pub(super) extern "system" fn close_update(update: *mut Arc<Update>) {
    // SAFETY: as above.
    unsafe { close(update) }
}

pub(super) extern "system" fn room_async(store: *const Store, block: *mut Block) -> HRESULT {
    // SAFETY: the game's handle.
    let store = unsafe { held(store) };
    answered(
        block,
        store.map(|store| {
            let _turn = turn();
            Outcome::of(room_left(&store.root) as i64)
        }),
    )
}
pub(super) extern "system" fn room(block: *mut Block, out: *mut i64) -> HRESULT {
    outcome(block).map_or_else(|e| e, |bytes: i64| put(out, bytes))
}

pub(super) extern "system" fn remove_async(store: *const Store, name: *const c_char, block: *mut Block) -> HRESULT {
    // SAFETY: the game's handle.
    let gone = unsafe { held(store) }.and_then(|store| {
        let name = slot_name(name)?;
        let _turn = turn();
        let gone = remove(&store.root, &name);
        tracing::info!("saves: {name} removed: {gone:?}");
        gone
    });
    answered(block, gone.map(|()| Outcome::nothing()))
}
/// The answer of work that has no more to say.
pub(super) extern "system" fn plain_answer(block: *mut Block) -> HRESULT {
    tasks::status(block, false)
}

fn tell_of(root: &Path, which: Option<&str>, context: *mut c_void, tell: OfSlot) -> HRESULT {
    let about = |saved: Saved| {
        let changed = std::fs::metadata(saved.folder.join(MANIFEST)).and_then(|meta| meta.modified());
        let since = changed.ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |since| since.as_secs());
        (c_string(&saved.name), c_string(&saved.shown), saved.parts.len(), saved.bytes(), since)
    };
    let found: Vec<_> = {
        let _turn = turn();
        let patience = Patience::of(PATIENCE);
        let slots = match which {
            Some(name) => {
                let slot = slot_folder(root, name);
                patience.with(|| latest(&slot)).map(|saved| saved.into_iter().filter(|saved| saved.name == name).collect::<Vec<_>>())
            }
            // (The game reads the header of each for its list, and gives the whole list up at the first that has none: such a one is left out, so that the
            // others can be played. It stays on the disk as it is.)
            None => slots(root, &patience, &OUT_OF_REACH).map(|mut slots| {
                slots.retain(|saved| {
                    let has = saved.parts.iter().any(|(part, size)| part == HEADER && *size > 0);
                    if !has {
                        tracing::warn!("saves: {} has no \"{HEADER}\": it is left out of the game's list, which would end there ({})", saved.name, saved.folder.display());
                    }
                    has
                });
                slots
            }),
        };
        match slots {
            Ok(slots) => slots.into_iter().map(about).collect(),
            Err(e) => return failed(which.unwrap_or("which there are"), &e),
        }
    };
    for (name, shown, parts, bytes, since) in &found {
        let info = SlotInfo {
            name: name.as_ptr(),
            shown: shown.as_ptr(),
            parts: *parts as u32,
            bytes: *bytes,
            changed: *since as i64,
            elsewhere_newer: false,
        };
        if !tell(&info, context) {
            break;
        }
    }
    S_OK
}

pub(super) extern "system" fn slot_info(store: *const Store, name: *const c_char, context: *mut c_void, tell: Option<OfSlot>) -> HRESULT {
    // SAFETY: the game's handle.
    let (Ok(store), Some(tell)) = (unsafe { held(store) }, tell) else { return E_INVALIDARG };
    slot_name(name).map_or_else(|e| e, |name| tell_of(&store.root, Some(&name), context, tell))
}

pub(super) extern "system" fn each_slot(store: *const Store, context: *mut c_void, tell: Option<OfSlot>) -> HRESULT {
    // SAFETY: the game's handle.
    let (Ok(store), Some(tell)) = (unsafe { held(store) }, tell) else { return E_INVALIDARG };
    tell_of(&store.root, None, context, tell)
}

pub(super) extern "system" fn slot(store: *const Store, name: *const c_char, out: *mut usize) -> HRESULT {
    // SAFETY: the game's handle.
    let slot = unsafe { held(store) }.and_then(|store| Ok(Slot { root: store.root.clone(), name: slot_name(name)? }));
    slot.map_or_else(|e| e, |slot| put(out, give(slot)))
}

/// Every part of a slot whose name begins with `begins`.
pub(super) extern "system" fn each_part(slot: *const Slot, begins: *const c_char, context: *mut c_void, tell: Option<OfPart>) -> HRESULT {
    // SAFETY: the game's handle.
    let (Ok(slot), Some(tell)) = (unsafe { held(slot) }, tell) else { return E_INVALIDARG };
    let begins = text(begins).unwrap_or_default();
    let saved = {
        let _turn = turn();
        let folder = slot_folder(&slot.root, &slot.name);
        // (Its list ends here then; the next one is without this slot.)
        Patience::of(PATIENCE).with(|| latest(&folder)).inspect_err(|e| {
            if of_windows(e) {
                lock(&OUT_OF_REACH).insert(folder.clone());
            }
        })
    };
    let parts = match saved {
        Ok(saved) => saved.map_or_else(Vec::new, |saved| saved.parts),
        Err(e) => {
            // (Whatever is answered, the game's list ends here. The next one is without it.)
            let _ = failed(&slot.name, &e);
            tracing::warn!("saves: {}: its parts cannot be told of, and the game's list of saves ends there this time", slot.name);
            return S_OK;
        }
    };
    for (name, bytes) in parts.iter().filter(|(name, _)| name.starts_with(&begins)) {
        let Ok(bytes) = u32::try_from(*bytes) else { return NO_ACCESS };
        let name = c_string(name);
        if !tell(&PartInfo { name: name.as_ptr(), bytes }, context) {
            break;
        }
    }
    S_OK
}

/// # Safety
/// `names` is nothing (all parts) or that many texts.
unsafe fn wanted(names: *const *const c_char, count: u32) -> Option<Vec<String>> {
    if names.is_null() {
        return None;
    }
    // SAFETY: by contract.
    let names = unsafe { std::slice::from_raw_parts(names, count as usize) };
    Some(names.iter().map(|&name| text(name).unwrap_or_default()).collect())
}

type Parts = Vec<(String, Vec<u8>)>;

/// The records, then every name with its end and its contents, without gaps: the game reckons the room for them itself.
fn room_for(parts: &Parts) -> usize {
    parts.iter().map(|(name, bytes)| size_of::<PartRead>() + name.len() + 1 + bytes.len()).sum()
}

/// # Safety
/// `size` bytes at `out` are the caller's to give.
unsafe fn lay_out(parts: &Parts, out: *mut u8, size: usize) -> Result<u32, HRESULT> {
    if parts.is_empty() {
        return Ok(0);
    }
    if out.is_null() || size < room_for(parts) {
        return Err(NO_ROOM_GIVEN);
    }
    let mut at = parts.len() * size_of::<PartRead>();
    for (n, (name, bytes)) in parts.iter().enumerate() {
        // SAFETY: within the room reckoned above.
        unsafe {
            let (name_at, data_at) = (out.add(at), out.add(at + name.len() + 1));
            name_at.copy_from_nonoverlapping(name.as_ptr(), name.len());
            name_at.add(name.len()).write(0);
            data_at.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            let record = PartRead { name: name_at as usize, bytes: bytes.len() as u32, data: data_at as usize };
            out.cast::<PartRead>().add(n).write_unaligned(record);
        }
        at += name.len() + 1 + bytes.len();
    }
    Ok(parts.len() as u32)
}

/// # Safety
/// As for [`wanted`].
unsafe fn read_now(slot: *const Slot, names: *const *const c_char, count: u32) -> Result<Parts, HRESULT> {
    // SAFETY: the game's handle, and by contract.
    let (slot, names) = unsafe { (held(slot)?, wanted(names, count)) };
    let _turn = turn();
    read(&slot.root, &slot.name, names)
}

pub(super) extern "system" fn read_parts(slot: *const Slot, names: *const *const c_char, count: *mut u32, size: usize, out: *mut u8) -> HRESULT {
    // SAFETY: the caller's count (how many are asked for, then how many there are), names and room.
    let laid = unsafe {
        let asked = count.as_ref().copied().unwrap_or(0);
        read_now(slot, names, asked).and_then(|parts| lay_out(&parts, out, size))
    };
    laid.map_or_else(|e| e, |parts| put(count, parts))
}

pub(super) extern "system" fn read_async(slot: *const Slot, names: *const *const c_char, count: u32, block: *mut Block) -> HRESULT {
    // SAFETY: the caller's names.
    let parts = unsafe { read_now(slot, names, count) };
    answered(
        block,
        parts.map(|parts| {
            let room = room_for(&parts);
            Outcome::sized(parts, room)
        }),
    )
}

pub(super) extern "system" fn parts_read(block: *mut Block, size: usize, out: *mut u8, count: *mut u32) -> HRESULT {
    let mut needed = 0;
    let answer = tasks::size(block, &mut needed);
    if answer.is_err() {
        return answer;
    }
    // (Too little room leaves them there for the next try.)
    if size < needed || (out.is_null() && needed > 0) {
        return NO_ROOM_GIVEN;
    }
    // SAFETY: the caller's room.
    let laid = outcome::<Parts>(block).and_then(|parts| unsafe { lay_out(&parts, out, size) });
    laid.map_or_else(|e| e, |parts| put(count, parts))
}

pub(super) extern "system" fn update(slot: *const Slot, shown: *const c_char, out: *mut usize) -> HRESULT {
    // SAFETY: the game's handle.
    let Ok(slot) = (unsafe { held(slot) }) else { return E_INVALIDARG };
    let update = Update { root: slot.root.clone(), name: slot.name.clone(), shown: text(shown), changes: Vec::new() };
    put(out, give(Arc::new(update)))
}

pub(super) extern "system" fn write_part(update: *mut Arc<Update>, name: *const c_char, data: *const u8, size: usize) -> HRESULT {
    // SAFETY: the game's handle, which one thread uses at a time.
    let (Some(update), Some(name)) = (unsafe { update.as_mut() }, text(name)) else { return E_INVALIDARG };
    if name.is_empty() || (data.is_null() && size > 0) {
        return E_INVALIDARG;
    }
    if size > AT_ONCE {
        return TOO_MUCH_AT_ONCE;
    }
    // SAFETY: the caller's bytes.
    let bytes = if size == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(data, size) }.to_vec() };
    Arc::make_mut(update).changes.push((name, Some(bytes)));
    S_OK
}

/// The update goes to disk behind the game's back, in the order it was handed in; from then on nothing can call it off.
pub(super) extern "system" fn write_async(update: *const Arc<Update>, block: *mut Block) -> HRESULT {
    // SAFETY: the game's handle; the update itself is shared, not copied.
    let update = match unsafe { held(update) } {
        Ok(update) => update.clone(),
        Err(e) => return e,
    };
    let call = match tasks::begin_taken(block) {
        Ok(call) => call,
        Err(e) => return e,
    };
    let (asked, ticket) = (Instant::now(), ticket());
    // (Who leaves the game from its pause menu waits until this one is on the disk.)
    let number = leonida_native_usual::modules::xgamesave::begins(&update.name);
    tasks::on_the_pool(Box::new(move || {
        let done = {
            let _turn = ticket.come();
            write(&update.root, &update.name, update.shown.as_deref(), &update.changes)
        };
        if matches!(done, Err(NO_ACCESS | DISK_FULL)) {
            tell("notice.folder.saves", &update.root);
        }
        leonida_native_usual::modules::xgamesave::ends(number, done.as_ref().map_or_else(|e| e.0, |()| 0));
        let bytes: usize = update.changes.iter().filter_map(|(_, bytes)| bytes.as_ref().map(Vec::len)).sum();
        let after = asked.elapsed().as_millis();
        tracing::info!("saves: {}: {} parts, {bytes} bytes, after {after} ms: {done:?}", update.name, update.changes.len());
        call.finish(done.map(|()| Outcome::nothing()));
    }));
    S_OK
}

#[cfg(test)]
mod tests {
    use super::super::tasks::tests::block;
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// A folder of the test's own, gone with it.
    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Folder {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let folder = std::env::temp_dir().join(format!("leonida-native-saves-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed))).join("saves").join("default");
            std::fs::create_dir_all(&folder).unwrap();
            Folder(folder)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.ancestors().nth(2).unwrap());
        }
    }
    /// The versions of a slot, as their folders are called but for the mark.
    fn there(slot: &Path) -> Vec<String> {
        versions(slot).unwrap().iter().map(|v| format!("v{}{}", v.number, if v.next.is_some() { " old" } else { "" })).collect()
    }
    fn aside(folder: &Folder) -> usize {
        std::fs::read_dir(folder.0.ancestors().nth(2).unwrap().join(ASIDE)).map_or(0, Iterator::count)
    }

    fn new(name: &str, bytes: &[u8]) -> (String, Option<Vec<u8>>) {
        (name.into(), Some(bytes.to_vec()))
    }
    fn all(root: &Path, name: &str) -> Vec<(String, Vec<u8>)> {
        read(root, name, None).unwrap()
    }
    fn listed(root: &Path) -> Vec<Saved> {
        slots(root, &Patience::of(PATIENCE), &OUT_OF_REACH).unwrap()
    }

    #[test]
    fn a_slot_is_what_was_written_last() {
        let folder = Folder::new();
        let root = &folder.0;
        assert_eq!(read(root, "Player", None), Err(NO_SUCH_PART));
        write(root, "Player", Some("Player One"), &vec![new("b", b"22"), new("a", b"1")]).unwrap();
        assert_eq!(all(root, "Player"), [("a".into(), b"1".to_vec()), ("b".into(), b"22".to_vec())]);
        // One part changes, one goes, one comes; what is said last counts; the name to show stays.
        write(root, "Player", None, &vec![new("c", b"x"), ("a".into(), None), new("c", b"333")]).unwrap();
        assert_eq!(all(root, "Player"), [("b".into(), b"22".to_vec()), ("c".into(), b"333".to_vec())]);
        let [saved] = &listed(root)[..] else { panic!("one slot") };
        assert_eq!((&*saved.name, &*saved.shown, saved.bytes(), saved.number, saved.highest), ("Player", "Player One", 5, 2, 2));
        assert_eq!(read(root, "Player", Some(vec!["c".into()])).unwrap(), [("c".into(), b"333".to_vec())]);
        assert_eq!(read(root, "Player", Some(vec!["a".into()])), Err(NO_SUCH_PART));
        remove(root, "Player").unwrap();
        remove(root, "Player").unwrap();
        assert!(listed(root).is_empty());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
    }

    #[test]
    fn the_version_before_the_last_stays_under_the_other_engines_name() {
        let folder = Folder::new();
        let root = &folder.0;
        let slot = slot_folder(root, "Player");
        let save = |n: u8| write(root, "Player", None, &vec![new("one", &[n])]).unwrap();
        [1, 2, 3].into_iter().for_each(save);
        assert_eq!(there(&slot), ["v3", "v2 old"]);
        assert_eq!(versions(&slot).unwrap()[1].next, Some(mark(3, &slot.join("v3"))));
        // The newest broke: the one before it counts, the next is higher than both, and what broke is kept elsewhere.
        std::fs::remove_file(slot.join("v3/0")).unwrap();
        assert_eq!(all(root, "Player"), [("one".into(), vec![2])]);
        save(4);
        assert_eq!((there(&slot), aside(&folder)), (vec!["v4".into(), "v2 old".into()], 1));
        // So is one that this game knows nothing of, as a program that synchronises folders may put it there.
        commit(&slot, 3, "Player", "", &[("one", Part::New(b"another PC's"))], &Patience::of(PATIENCE)).unwrap();
        save(5);
        assert_eq!((there(&slot), aside(&folder)), (vec!["v5".into(), "v4 old".into()], 2));
        assert_eq!(listed(root)[0].bytes(), 1, "only the last one counts for the room there is");
        // One whose manifest was written over, its length as before, is not whole; one of a later version of ours is nobody's to replace.
        let manifest = slot.join("v5").join(MANIFEST);
        let was = std::fs::read(&manifest).unwrap();
        std::fs::write(&manifest, vec![0; was.len()]).unwrap();
        assert_eq!(all(root, "Player"), [("one".into(), vec![4])]);
        std::fs::write(&manifest, b"another way").unwrap();
        std::fs::write(slot.join("v5").join(HASH), fnv1a(b"another way").to_le_bytes()).unwrap();
        assert_eq!(read(root, "Player", None), Err(NO_ACCESS));
        assert_eq!(write(root, "Player", None, &vec![new("one", b"6")]), Err(NO_ACCESS));
        assert_eq!(there(&slot), ["v5", "v4 old"]);
    }

    #[test]
    fn another_pcs_version_is_set_aside_and_never_removed() {
        let folder = Folder::new();
        let root = &folder.0;
        let slot = slot_folder(root, "Player");
        let save = |n: u8| write(root, "Player", None, &vec![new("one", &[n])]).unwrap();
        let theirs = |number| {
            let parts = [("one", Part::New(b"theirs")), ("two", Part::New(b"theirs"))];
            commit(&slot, number, "Player", "", &parts, &Patience::of(PATIENCE)).unwrap();
        };
        let holds = |one: &[u8], two: &[u8]| assert_eq!(all(root, "Player"), [("one".into(), one.to_vec()), ("two".into(), two.to_vec())]);
        let aside = root.ancestors().nth(2).unwrap().join(ASIDE);
        // (Versions, not the folders `aside` counts.)
        let kept = || std::fs::read_dir(&aside).unwrap().flat_map(|of| std::fs::read_dir(of.unwrap().path()).unwrap()).count();
        write(root, "Player", None, &vec![new("one", &[1]), new("two", b"ours")]).unwrap();
        // Between two saves, with a higher number: what is not written again is still the game's own.
        theirs(8);
        save(2);
        assert_eq!((there(&slot), kept()), (vec!["v9".into()], 2));
        holds(&[2], b"ours");
        save(3);
        assert_eq!((there(&slot), kept()), (vec!["v10".into(), "v9 old".into()], 2));
        // Read, it is what the game goes on from; but it came behind its back, so all of it stays.
        theirs(20);
        holds(b"theirs", b"theirs");
        save(4);
        assert_eq!((there(&slot), kept()), (vec!["v21".into()], 5));
        holds(&[4], b"theirs");
        // What comes back into a slot that was taken away.
        remove(root, "Player").unwrap();
        theirs(5);
        save(6);
        assert_eq!((there(&slot), kept()), (vec!["v6".into()], 6));
    }

    #[test]
    fn what_was_left_to_go_stays_where_another_pcs_version_came() {
        let folder = Folder::new();
        let root = &folder.0;
        let slot = slot_folder(root, "Player");
        write(root, "Player", None, &vec![new("one", b"1")]).unwrap();
        write(root, "Player", None, &vec![new("one", b"2")]).unwrap();
        // As if somebody had held the first one when the second took its place.
        let old = versions(&slot).unwrap().into_iter().find(|v| v.next.is_some()).unwrap().folder;
        std::fs::rename(&old, slot.join("v1")).unwrap();
        lock(&LEFT).insert(slot.join("v1"));
        commit(&slot, 8, "Player", "", &[("one", Part::New(b"theirs"))], &Patience::of(PATIENCE)).unwrap();
        write(root, "Player", None, &vec![new("one", b"3")]).unwrap();
        assert_eq!(there(&slot), ["v9"]);
        let aside = std::fs::read_dir(root.ancestors().nth(2).unwrap().join(ASIDE)).unwrap();
        let mut kept: Vec<_> = aside.flat_map(|of| std::fs::read_dir(of.unwrap().path()).unwrap()).map(|v| v.unwrap().file_name()).collect();
        kept.sort();
        assert_eq!(kept, ["v1", "v2", "v8"]);
        assert!(!lock(&LEFT).contains(&slot.join("v1")));
    }

    #[test]
    fn a_damaged_version_does_not_lead_back_behind_a_newer_whole_one() {
        let folder = Folder::new();
        let root = &folder.0;
        let slot = slot_folder(root, "Player");
        write(root, "Player", None, &vec![new("one", b"old"), new("two", b"old")]).unwrap();
        write(root, "Player", None, &vec![new("two", b"new")]).unwrap();
        commit(&slot, 8, "Player", "", &[("one", Part::New(b"old")), ("two", Part::New(b"new"))], &Patience::of(PATIENCE)).unwrap();
        std::fs::remove_file(slot.join("v2").join("1")).unwrap();
        write(root, "Player", None, &vec![new("one", b"new")]).unwrap();
        assert_eq!(all(root, "Player"), [("one".into(), b"new".to_vec()), ("two".into(), b"new".to_vec())]);
        assert_eq!(there(&slot), ["v9"]);
        // And where its number lies between the two, which a damaged one had set apart.
        std::fs::create_dir(slot.join("v12")).unwrap();
        write(root, "Player", None, &vec![new("two", b"newer")]).unwrap();
        commit(&slot, 11, "Player", "", &[("one", Part::New(b"new")), ("two", Part::New(b"newer"))], &Patience::of(PATIENCE)).unwrap();
        std::fs::remove_file(slot.join("v13").join("1")).unwrap();
        write(root, "Player", None, &vec![new("one", b"newer")]).unwrap();
        assert_eq!(all(root, "Player"), [("one".into(), b"newer".to_vec()), ("two".into(), b"newer".to_vec())]);
        assert_eq!(there(&slot), ["v14"]);
    }

    #[test]
    fn a_version_with_another_date_is_not_gone_back_from() {
        let folder = Folder::new();
        let root = &folder.0;
        let slot = slot_folder(root, "Player");
        write(root, "Player", None, &vec![new("one", b"old"), new("two", b"old")]).unwrap();
        write(root, "Player", None, &vec![new("one", b"new")]).unwrap();
        let manifest = std::fs::File::options().write(true).open(slot.join("v2").join(MANIFEST)).unwrap();
        manifest.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(86_400 * 365 * 40)).unwrap();
        drop(manifest);
        write(root, "Player", None, &vec![new("two", b"new")]).unwrap();
        assert_eq!(there(&slot), ["v3"]);
        assert_eq!(all(root, "Player"), [("one".into(), b"new".to_vec()), ("two".into(), b"new".to_vec())]);
    }

    #[test]
    fn names_of_versions() {
        assert_eq!(["v7", "v12.old-00000000000000ff"].map(version), [Some((7, None)), Some((12, Some(255)))]);
        for other in ["v", "v0", "v07", "v7.new", "v7.old-", "v7.old-ff", "v7.broken", "x", "v+7", "v7.old-zzzzzzzzzzzzzzzz"] {
            assert_eq!(version(other), None, "{other}");
        }
    }

    /// Somebody else has a file open: `others` says with what others may do meanwhile.
    fn held_open(path: &Path, others: u32) -> std::io::Result<std::fs::File> {
        use std::os::windows::fs::OpenOptionsExt as _;
        std::fs::File::options().read(true).share_mode(others).open(path)
    }

    #[test]
    fn what_somebody_looks_into_for_a_moment_is_waited_for() {
        const ALL: u32 = 7;
        let folder = Folder::new();
        let root = &folder.0;
        let slot = slot_folder(root, "Player");
        write(root, "Player", None, &vec![new("one", b"1"), new("two", b"2")]).unwrap();
        // A scanner has the next version's first file open as soon as it is there, whatever it lets others do. Windows renames no folder then: the save is
        // made all the same, and at once. (On a busy PC the scanner may come too late, and find the folder renamed: it has the one after it, then.)
        let caught = (2..30).find(|version| {
            let file = slot.join(format!("v{version}.new/0"));
            let (tell, over) = std::sync::mpsc::channel::<()>();
            let scanner = std::thread::spawn(move || {
                let held = loop {
                    match held_open(&file, ALL) {
                        Ok(held) => break held,
                        Err(_) if over.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected) => return false,
                        Err(_) => std::hint::spin_loop(),
                    }
                };
                std::thread::sleep(Duration::from_millis(400));
                drop(held);
                true
            });
            write(root, "Player", None, &vec![new("one", b"11")]).unwrap();
            let at_once = !scanner.is_finished();
            drop(tell);
            assert_eq!(all(root, "Player"), [("one".into(), b"11".to_vec()), ("two".into(), b"2".to_vec())]);
            let held = scanner.join().unwrap();
            assert!(!held || at_once, "the save waited for the scanner");
            assert_eq!(all(root, "Player"), [("one".into(), b"11".to_vec()), ("two".into(), b"2".to_vec())]);
            held
        });
        let last = slot.join(format!("v{}", caught.expect("it was never held: the test shows nothing")));
        // Another one lets nobody read a file for a while: it is not taken for a slot with nothing in it.
        for name in ["manifest", "blobs", "0"] {
            let held = held_open(&last.join(name), 0).unwrap();
            let ends = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                drop(held);
            });
            assert_eq!((listed(root).len(), all(root, "Player").len()), (1, 2));
            ends.join().unwrap();
        }
    }

    #[test]
    fn a_list_without_a_slot_that_cannot_be_read_is_an_error() {
        extern "system" fn count(_: *const SlotInfo, context: *mut c_void) -> bool {
            // SAFETY: this test's number.
            unsafe { *context.cast::<u32>() += 1 };
            true
        }
        let folder = Folder::new();
        let root = &folder.0;
        for name in ["a", "b", "c"] {
            write(root, name, None, &vec![new(HEADER, b"1")]).unwrap();
        }
        let store = Store { root: root.clone() };
        let list = || {
            let mut told = 0_u32;
            (each_slot(&store, (&raw mut told).cast(), Some(count)), told)
        };
        assert_eq!(list(), (S_OK, 3));
        // One that is broken for good has nothing to go on with, and is left out.
        std::fs::remove_file(slot_folder(root, "c").join("v1/0")).unwrap();
        assert_eq!(list(), (S_OK, 2));
        let held = held_open(&slot_folder(root, "b").join("v1/manifest"), 0).unwrap();
        let began = Instant::now();
        assert_eq!(list(), (NO_ACCESS, 0));
        assert!(began.elapsed() < PATIENCE + Duration::from_secs(1));
        // It stays so: the others can be played, it costs no time any more, and nobody writes over it.
        let began = Instant::now();
        assert_eq!(list(), (S_OK, 1));
        let told = |name: &std::ffi::CStr| {
            let mut told = 0_u32;
            (slot_info(&store, name.as_ptr(), (&raw mut told).cast(), Some(count)), told)
        };
        assert_eq!((told(c"a"), told(c"nobody")), ((S_OK, 1), (S_OK, 0)));
        assert_eq!(used(root), 1);
        write(root, "a", None, &vec![new(HEADER, b"22")]).unwrap();
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
        assert_eq!(write(root, "b", None, &vec![new(HEADER, b"over it")]), Err(NO_ACCESS));
        drop(held);
        assert_eq!((list(), told(c"b")), ((S_OK, 2), (S_OK, 1)));
        assert_eq!(all(root, "b"), [(HEADER.into(), b"1".to_vec())]);
        // One with a part that cannot be read looks as good as any, until somebody wants to read it.
        let held = held_open(&slot_folder(root, "b").join("v1/0"), 0).unwrap();
        assert_eq!(list(), (S_OK, 2));
        assert_eq!(read(root, "b", None), Err(NO_ACCESS));
        assert_eq!((list(), list()), ((S_OK, 1), (S_OK, 1)));
        // Several with the same trouble are one error.
        drop(held);
        assert_eq!(list(), (S_OK, 2));
        let held = [("a", "v2"), ("b", "v1")].map(|(slot, version)| held_open(&slot_folder(root, slot).join(version).join(MANIFEST), 0).unwrap());
        assert_eq!((list(), list()), ((NO_ACCESS, 0), (S_OK, 0)));
        drop(held);
        assert_eq!(list(), (S_OK, 2));
    }

    #[test]
    fn the_files_are_those_of_the_saves_there_are() {
        let folder = Folder::new();
        let root = &folder.0;
        write(root, "SARC0015", Some("SARC0015"), &vec![new("Save Game Header", b"head"), new("Save Game Data", b"data")]).unwrap();
        let slot = root.join("SARC0015~f3ad35e1a05a7da0");
        let version = slot.join("v1");
        assert_eq!(std::fs::read(version.join("0")).unwrap(), b"data");
        assert_eq!(std::fs::read(version.join("1")).unwrap(), b"head");
        assert_eq!(std::fs::read(version.join("blobs")).unwrap(), [2, 0, 0, 0]);
        let manifest = std::fs::read(version.join("manifest")).unwrap();
        assert_eq!(manifest, b"\x08\0\0\0SARC0015\x08\0\0\0SARC0015\x0E\0\0\0Save Game Data\x10\0\0\0Save Game Header");
        assert_eq!(std::fs::read(version.join("hash")).unwrap(), fnv1a(&manifest).to_le_bytes());
        assert_eq!(std::fs::read_dir(&version).unwrap().count(), 5);
        // A slot's name in full: folders, signs, length.
        assert_eq!(slot_folder(Path::new(""), "a/b.c").to_str().unwrap().split('~').next(), Some("a%2Fb%2Ec"));
        assert!(slot_folder(Path::new(""), &"x".repeat(200)).to_str().unwrap().len() == 117);
        // Saves of before the count, and of before the hash.
        std::fs::remove_file(version.join("blobs")).unwrap();
        std::fs::remove_file(version.join("hash")).unwrap();
        assert_eq!(all(root, "SARC0015").len(), 2);
    }

    #[test]
    fn a_broken_version_does_not_stand_in_for_a_whole_one() {
        let folder = Folder::new();
        let root = &folder.0;
        write(root, "test", None, &vec![new("one", b"last good")]).unwrap();
        let slot = slot_folder(root, "test");
        // Cut off, without its part, another slot's, with a wrong count, and half made.
        std::fs::create_dir(slot.join("v2")).unwrap();
        std::fs::write(slot.join("v2/manifest"), b"\x04\0\0\0te").unwrap();
        std::fs::create_dir(slot.join("v3")).unwrap();
        std::fs::write(slot.join("v3/manifest"), manifest("test", "", ["missing"].into_iter())).unwrap();
        assert!(commit(&slot, 4, "another", "", &[("one", Part::New(b"wrong slot"))], &Patience::of(PATIENCE)).is_err());
        commit(&slot, 5, "test", "", &[("one", Part::New(b"wrong count"))], &Patience::of(PATIENCE)).unwrap();
        std::fs::write(slot.join("v5/blobs"), [9, 0, 0, 0]).unwrap();
        std::fs::create_dir(slot.join("v6.new")).unwrap();
        std::fs::write(slot.join("v6.new/0"), b"half").unwrap();
        assert_eq!(all(root, "test"), [("one".into(), b"last good".to_vec())]);
        // Reading leaves everything where it is; the next one is higher than all of them, and they are set aside then.
        assert_eq!(there(&slot), ["v5", "v4", "v3", "v2", "v1"]);
        write(root, "test", None, &vec![new("one", b"next")]).unwrap();
        assert_eq!((there(&slot), slot.join("v6.new").exists()), (vec!["v6".into(), "v1 old".into()], false));
        assert_eq!(all(root, "test"), [("one".into(), b"next".to_vec())]);
        // With nothing whole left the slot is not taken for an empty one. What is there stays, out of the way, and the game can save again.
        std::fs::remove_file(slot.join("v6/0")).unwrap();
        std::fs::remove_dir_all(&versions(&slot).unwrap()[1].folder).unwrap();
        assert_eq!(read(root, "test", None), Err(NO_ACCESS));
        assert_eq!(there(&slot), ["v6"]);
        write(root, "test", None, &vec![new("one", b"anew")]).unwrap();
        assert_eq!((there(&slot), slot.join("v6.broken/manifest").is_file()), (vec!["v7".into()], true));
        assert_eq!(all(root, "test"), [("one".into(), b"anew".to_vec())]);
    }

    #[test]
    fn what_leads_elsewhere_is_no_save_and_what_onedrive_marks_is_one() {
        let folder = Folder::new();
        let root = &folder.0;
        write(root, "test", None, &vec![new("one", b"1")]).unwrap();
        let version = slot_folder(root, "test").join("v1");
        // (A link needs no rights when it is one of folders.)
        let link = slot_folder(root, "test").join("v2");
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&version).output().unwrap();
        assert!(made.status.success() && link.join("manifest").is_file(), "{made:?}");
        let why = latest(&slot_folder(root, "test")).unwrap_err();
        assert!(!of_windows(&why) && why.kind() != ErrorKind::InvalidData, "{why}");
        assert_eq!(write(root, "test", None, &vec![new("one", b"2")]), Err(NO_ACCESS));
        std::fs::remove_dir(&link).unwrap();
        assert_eq!(all(root, "test"), [("one".into(), b"1".to_vec())]);
    }

    #[test]
    fn what_stays_is_there_and_the_limits_hold() {
        let folder = Folder::new();
        let root = &folder.0;
        write(root, "test", None, &vec![new("big", &[7; 4096]), new("small", b"1")]).unwrap();
        write(root, "test", None, &vec![new("small", b"2")]).unwrap();
        assert_eq!(all(root, "test"), [("big".into(), vec![7; 4096]), ("small".into(), b"2".to_vec())]);
        assert_eq!(room_left(root), (LIMIT - 4097).min(free_on_disk(root)));
        let much = vec![new("much", &vec![0; AT_ONCE + 1])];
        assert_eq!(write(root, "test", None, &much), Err(TOO_MUCH_AT_ONCE));
        assert_eq!(all(root, "test").len(), 2);
        // A full store: files without contents on disk, whose sizes count.
        let full = slot_folder(root, "full");
        commit(&full, 1, "full", "", &[("all", Part::New(b""))], &Patience::of(PATIENCE)).unwrap();
        std::fs::File::options().write(true).open(full.join("v1/0")).unwrap().set_len(LIMIT - 4097).unwrap();
        assert_eq!(write(root, "test", None, &vec![new("small", b"22")]), Err(OVER_THE_LIMIT));
        // What it replaces counts for it.
        assert_eq!(write(root, "test", None, &vec![new("small", b"3")]), Ok(()));
        assert_eq!(room_left(root), 0);
    }

    /// What was handed in before the end is waited for, and nothing begins behind it.
    #[test]
    fn the_last_turn_is_never_given_back() {
        let line = Arc::new(Line { turns: Mutex::new((2, 1)), moved: Condvar::new() });
        assert!(!line.shut(Duration::from_millis(5)), "one is at work still");
        let line = Arc::new(Line { turns: Mutex::new((2, 1)), moved: Condvar::new() });
        let theirs = line.clone();
        let writes = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            lock(&theirs.turns).1 += 1;
            theirs.moved.notify_all();
        });
        assert!(line.shut(Duration::from_secs(20)));
        writes.join().unwrap();
        assert_eq!(*lock(&line.turns), (3, 2), "the next one asked for waits for a turn that does not end");
    }

    #[test]
    fn names_the_game_may_not_use() {
        let c = |name: &str| slot_name(c_string(name).as_ptr());
        for good in ["Player", "SARC0015", "a/b/c.d-e", "x_1"] {
            assert_eq!(c(good), Ok(good.into()));
        }
        for bad in ["", "a/", "a b", "../x", "a..b", "a.", "a.b/c", "ä", &"x".repeat(257)] {
            assert_eq!(c(bad), Err(BAD_NAME), "{bad}");
        }
        assert_eq!(slot_name(std::ptr::null()), Err(E_INVALIDARG));
    }

    /// The game gives its list up at the first without a header, or with an empty one: such a one is not in it, and still there.
    #[test]
    fn a_save_without_a_header_does_not_hide_the_others() {
        extern "system" fn note(info: *const SlotInfo, context: *mut c_void) -> bool {
            // SAFETY: this test's list, and what it is told of.
            let told = unsafe { &mut *context.cast::<Vec<String>>() };
            // SAFETY: as above.
            told.push(text(unsafe { (*info).name }).unwrap());
            told.len() < 3
        }
        let folder = Folder::new();
        for (name, part) in [("SARC0000", "Save Game Data"), ("SARC0001", HEADER), ("SARC0002", HEADER), ("SARC0003", HEADER), ("SARC0004", HEADER)] {
            write(&folder.0, name, None, &vec![new(part, if name == "SARC0003" { b"" } else { b"1" })]).unwrap();
        }
        let mut told: Vec<String> = Vec::new();
        assert_eq!(tell_of(&folder.0, None, (&raw mut told).cast(), note), S_OK);
        assert_eq!(told, ["SARC0001", "SARC0002", "SARC0004"]);
        assert_eq!((listed(&folder.0).len(), all(&folder.0, "SARC0000").len()), (5, 1));
        // No more than the game wants to hear.
        write(&folder.0, "SARC0005", None, &vec![new(HEADER, b"1")]).unwrap();
        told.clear();
        assert_eq!((tell_of(&folder.0, None, (&raw mut told).cast(), note), told.len()), (S_OK, 3));
    }

    #[test]
    fn as_the_game_saves_and_loads() {
        let folder = Folder::new();
        let store = give(Store { root: folder.0.clone() }) as *const Store;
        let (name, header, data) = (c_string("SARC0000"), c_string("Save Game Header"), c_string("Save Game Data"));
        let mut handle = 0;
        assert_eq!(slot(store, name.as_ptr(), &mut handle), S_OK);
        let slot_of = handle as *mut Slot;
        // Two saves handed in one after another without waiting; the handle is closed at once.
        let done = [block(std::ptr::null(), std::ptr::null_mut(), None), block(std::ptr::null(), std::ptr::null_mut(), None)];
        for (n, &done) in done.iter().enumerate() {
            assert_eq!(update(slot_of, name.as_ptr(), &mut handle), S_OK);
            let update = handle as *mut Arc<Update>;
            assert_eq!(write_part(update, header.as_ptr(), [n as u8; 8].as_ptr(), 8), S_OK);
            assert_eq!(write_part(update, data.as_ptr(), [n as u8; 100].as_ptr(), 100), S_OK);
            assert_eq!(write_part(update, data.as_ptr(), std::ptr::null(), 100), E_INVALIDARG);
            assert_eq!(write_async(update, done), S_OK);
            close_update(update);
        }
        // Whoever reads now waits for both.
        extern "system" fn note(info: *const PartInfo, context: *mut c_void) -> bool {
            // SAFETY: this test's list, and what it is told of.
            unsafe { (*context.cast::<Vec<(String, u32)>>()).push((text((*info).name).unwrap(), (*info).bytes)) };
            true
        }
        let mut told: Vec<(String, u32)> = Vec::new();
        assert_eq!(each_part(slot_of, std::ptr::null(), (&raw mut told).cast(), Some(note)), S_OK);
        assert_eq!(told, [("Save Game Data".into(), 100), ("Save Game Header".into(), 8)]);
        for done in done {
            assert_eq!(tasks::status(done, true), S_OK);
            assert_eq!(plain_answer(done), S_OK);
        }
        assert!(settle(Duration::from_secs(1)));

        // Read into room the game reckons itself: 24 bytes, the name with its end and the contents of each.
        let room = 24 + 17 + 8 + 24 + 15 + 100;
        let wanted = [header.as_ptr(), data.as_ptr()];
        let mut out = vec![0_u8; room];
        let mut count = 2;
        assert_eq!(read_parts(slot_of, wanted.as_ptr(), &mut count, room - 1, out.as_mut_ptr()), NO_ROOM_GIVEN);
        assert_eq!(read_parts(slot_of, wanted.as_ptr(), &mut count, room, out.as_mut_ptr()), S_OK);
        let check = |out: &[u8]| {
            for (n, (name, bytes)) in [("Save Game Header", 8), ("Save Game Data", 100)].into_iter().enumerate() {
                // SAFETY: a record `lay_out` wrote, and what it leads to.
                unsafe {
                    let part = out.as_ptr().cast::<PartRead>().add(n).read_unaligned();
                    assert_eq!((text(part.name as *const c_char).unwrap(), part.bytes), (name.into(), bytes));
                    assert_eq!(std::slice::from_raw_parts(part.data as *const u8, bytes as usize), vec![1; bytes as usize]);
                }
            }
        };
        assert_eq!(count, 2);
        check(&out);
        // The same behind its back.
        let one = block(std::ptr::null(), std::ptr::null_mut(), None);
        assert_eq!(read_async(slot_of, wanted.as_ptr(), 2, one), S_OK);
        let mut size = 0;
        assert_eq!((tasks::size(one, &mut size), size), (S_OK, room));
        out.fill(0);
        assert_eq!(parts_read(one, room - 1, out.as_mut_ptr(), &mut count), NO_ROOM_GIVEN);
        assert_eq!(parts_read(one, room, out.as_mut_ptr(), &mut count), S_OK);
        check(&out);
        // An empty slot, the room left, and its end.
        assert_eq!(room_async(store, one), S_OK);
        let mut left = 0;
        assert_eq!(super::room(one, &mut left), S_OK);
        assert!(left > 0 && left as u64 <= LIMIT - 108);
        assert_eq!(remove_async(store, name.as_ptr(), one), S_OK);
        assert_eq!(plain_answer(one), S_OK);
        assert_eq!(read_async(slot_of, std::ptr::null(), 0, one), S_OK);
        assert_eq!(plain_answer(one), NO_SUCH_PART);
        close_slot(slot_of);
        close_store(store.cast_mut());
        for block in done.into_iter().chain([one]) {
            // SAFETY: the test's own blocks, all with their answers.
            drop(unsafe { Box::from_raw(block) });
        }
    }

    /// `LEONIDA_NATIVE_TEST_SAVES=<a copy of a configuration's folder>`: each slot written anew has the very files it had. (The oldest had no count of their
    /// parts: that is new then, and right.)
    #[test]
    #[ignore = "needs a copy of saves"]
    fn the_saves_there_are_read_and_written_alike() {
        let from = PathBuf::from(std::env::var_os("LEONIDA_NATIVE_TEST_SAVES").expect("LEONIDA_NATIVE_TEST_SAVES"));
        let folder = Folder::new();
        let slots = listed(&from);
        assert!(!slots.is_empty());
        for saved in slots {
            let changes = all(&from, &saved.name).into_iter().map(|(part, bytes)| (part, Some(bytes))).collect();
            write(&folder.0, &saved.name, Some(&saved.shown), &changes).unwrap();
            let made = latest(&slot_folder(&folder.0, &saved.name)).unwrap().unwrap();
            assert_eq!(made.folder.parent().unwrap().file_name(), saved.folder.parent().unwrap().file_name());
            let files = |of: &Path| {
                let mut files: Vec<_> = std::fs::read_dir(of).unwrap().map(|e| e.unwrap().path()).collect();
                files.sort();
                files.into_iter().map(|f| (f.file_name().unwrap().to_owned(), std::fs::read(f).unwrap())).collect::<Vec<_>>()
            };
            let (mut new, old) = (files(&made.folder), files(&saved.folder));
            if !old.iter().any(|(name, _)| name == HASH) {
                new.retain(|(name, _)| name != HASH);
            }
            let counted = old.iter().any(|(name, _)| name == COUNT);
            if !counted {
                let count = new.iter().position(|(name, _)| name == COUNT).map(|at| new.remove(at).1);
                assert_eq!(count, Some((saved.parts.len() as u32).to_le_bytes().to_vec()), "{}", saved.name);
            }
            assert!(new == old, "{}", saved.name);
            println!("{}: {} parts, {} bytes, alike{}", saved.name, saved.parts.len(), saved.bytes(), if counted { "" } else { ", and counted now" });
        }
    }

    /// `LEONIDA_TEST_SAVES_EXCHANGE=<folder>`: the usual engine's test of the same name and this one take turns there (`scripts/saves_between_engines.py`). Each
    /// finds what the other has left, byte by byte, and leaves the next save. What a turn has to find and to leave is a rule both know.
    #[test]
    fn saves_go_from_one_engine_to_the_other() {
        let Some(folder) = std::env::var_os("LEONIDA_TEST_SAVES_EXCHANGE").map(PathBuf::from) else {
            println!("SKIP: LEONIDA_TEST_SAVES_EXCHANGE is not set");
            return;
        };
        let root = folder.join("saves").join(format!("{:016X}", user::ID)).join(safe("a config/1"));
        std::fs::create_dir_all(&root).unwrap();
        let bytes = |turn: u8, len: usize| (0..len).map(|n| (n as u8).wrapping_mul(31) ^ turn).collect::<Vec<_>>();
        let turn = std::fs::read(folder.join("turn")).map_or(0, |turn| turn[0]);
        if turn > 0 {
            let found = listed(&root);
            let names: Vec<_> = found.iter().map(|saved| (&*saved.name, &*saved.shown, saved.number)).collect();
            assert_eq!(names, [("Player", "Ä name", u64::from(turn)), ("a/b.c-d", "", u64::from(turn))]);
            for name in ["Player", "a/b.c-d"] {
                let expected = [("Data", turn, 70_000), ("First", 1, 9), ("Header", turn, 8)].map(|(part, turn, len)| (part.to_owned(), bytes(turn, len)));
                assert_eq!(all(&root, name), expected, "{name}, turn {turn}");
                let mut slot = there(&slot_folder(&root, name));
                slot.retain(|version| version != &format!("v{turn}"));
                assert_eq!(slot, if turn > 1 { vec![format!("v{} old", turn - 1)] } else { vec![] }, "{name}, turn {turn}");
            }
            assert!(!folder.join(ASIDE).exists(), "nothing was in anybody's way");
        }
        let turn = turn + 1;
        for name in ["Player", "a/b.c-d"] {
            let mut changes = vec![new("Header", &bytes(turn, 8)), new("Data", &bytes(turn, 70_000))];
            changes.extend((turn == 1).then(|| new("First", &bytes(1, 9))));
            write(&root, name, (name == "Player" && turn == 1).then_some("Ä name"), &changes).unwrap();
        }
        std::fs::write(folder.join("turn"), [turn]).unwrap();
        println!("turn {turn}: left by this engine");
    }
}
