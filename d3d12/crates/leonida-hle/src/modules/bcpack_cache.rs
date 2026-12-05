//! A cache on disk of what DirectStorage's BCPack requests decoded to, so that the same request on the
//! next run is a file read and a copy: no zlib inflate and no BCPack decode.
//!
//! Ported from CNF-Larp `crates/larp-hle/src/modules/dstorage/store.rs` (GPL-3.0-or-later; the idea of
//! a persisted decoded-result store, its key made of what decides the bytes, its identity tied to the
//! decoder, a bounded queue of decoded bytes and one writer thread). The layout is ours: one file per
//! entry, written to a temporary name and renamed, so a run killed while writing leaves nothing half
//! served; the oldest entries go first when the folder is over its size.
//!
//! Off unless `LEONIDA_BCPACK_CACHE=1`. `LEONIDA_BCPACK_CACHE_GB=<n>` bounds the size (8 by default).
//! The folder is `bcpack-cache` under the player's data folder (`LEONIDA_DATA_DIR`), in a subfolder
//! named for the decoder's version: another decoder ignores the old entries and deletes that subfolder.
//!
//! An entry is keyed by the hash of the request's compressed bytes, its decoding options (zlib, the BC
//! format), the size between the zlib and BCPack stages, the destination size and the decoder's
//! version. A file holds a header (magic, format, length, a short hash of the decoded bytes) and the
//! decoded bytes. A read checks the file's size and the hash before the bytes are used; an entry that
//! fails is deleted and decoded again.
//!
//! Nothing here runs on the title's own threads except the lookup (a file read) in a request that is
//! already on a DirectStorage worker: results are copied to a queue (at most [`QUEUE_BYTES`]; more is
//! not stored, and counted) and written by one background thread. A write that fails because the disk
//! is full stops all writing, with one log line. These are the title's decoded data: they stay in the
//! player's data folder, never in the repository or in a test.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// The layout of an entry and what a key means. Raise it when either, or a stage before the decoder
/// (the zlib inflate), changes.
const FORMAT: u32 = 1;
/// The file a run writes in its folder when it opens it.
const USED: &str = ".used";
const MAGIC: [u8; 4] = *b"LBPC";
/// Magic, format, decoded length, short hash.
const HEADER: usize = 4 + 4 + 8 + 8;
/// Decoded bytes waiting for the writer.
const QUEUE_BYTES: u64 = 256 << 20;
const DEFAULT_GB: u64 = 8;
/// Smaller results decode faster than a file opens.
const MIN_ENTRY: usize = 16 << 10;
/// Write errors in a row, other than a full disk, after which writing stops.
const MAX_ERRORS: u32 = 8;
const REPORT_EVERY: Duration = Duration::from_secs(10);
/// A folder of another decoder, not used for this long, is deleted. Two builds that share a data folder
/// (a release and a beta) keep each other's entries until one of them is left alone this long.
const STALE_AFTER: Duration = Duration::from_secs(14 * 24 * 3600);
/// A temporary file older than this belongs to a run that died; younger ones may be another process's.
const TEMP_STALE: Duration = Duration::from_secs(3600);
/// Entries used since the writer last looked, whose files' dates it brings up to date.
const MAX_TOUCHES: usize = 4096;

type Key = [u8; 16];

/// Whether the cache is on, and its size in bytes: from the values of `LEONIDA_BCPACK_CACHE` and
/// `LEONIDA_BCPACK_CACHE_GB`. Off unless the first is `1`; a size that is not a positive number is the
/// default.
fn settings_from(on: Option<&str>, gb: Option<&str>) -> Option<u64> {
    if on.map(str::trim) != Some("1") {
        return None;
    }
    let gb = gb.and_then(|v| v.trim().parse::<u64>().ok()).filter(|&g| g > 0).unwrap_or(DEFAULT_GB);
    Some(gb.saturating_mul(1 << 30))
}

/// The cache of this process, if it is on. Opened by the first BCPack request.
pub(crate) fn global() -> Option<&'static Cache> {
    static CACHE: OnceLock<Option<Arc<Cache>>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let cap = settings_from(
                std::env::var("LEONIDA_BCPACK_CACHE").ok().as_deref(),
                std::env::var("LEONIDA_BCPACK_CACHE_GB").ok().as_deref(),
            )?;
            let dir = match leonida_core::Config::load().and_then(|c| c.data_subdir("bcpack-cache")) {
                Ok(dir) => dir,
                Err(error) => {
                    tracing::warn!(%error, "bcpack cache: no folder in the data directory; the cache stays off");
                    return None;
                }
            };
            tracing::info!(dir = %dir.display(), gb = cap >> 30, "bcpack cache: on");
            Some(Cache::open(&dir, cap, decoder_version()))
        })
        .as_deref()
}

/// A hash of the decoder's source and tables ([`leonida_formats::bcpack::IDENTITY`]) and [`FORMAT`].
pub(crate) fn decoder_version() -> Key {
    let mut hash = blake3::Hasher::new();
    hash.update(&FORMAT.to_le_bytes());
    for part in leonida_formats::bcpack::IDENTITY {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    short(hash.finalize())
}

fn short<const N: usize>(hash: blake3::Hash) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&hash.as_bytes()[..N]);
    out
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// What a request decodes to is fixed by these: the decoder, the decoding bits of its options, the
/// size between the stages, the destination size and the compressed bytes.
pub(crate) fn key(version: &Key, options: u64, intermediate: u32, destination: u32, source: &[u8]) -> Key {
    let mut hash = blake3::Hasher::new();
    hash.update(version);
    hash.update(&options.to_le_bytes());
    hash.update(&intermediate.to_le_bytes());
    hash.update(&destination.to_le_bytes());
    hash.update(&(source.len() as u64).to_le_bytes());
    hash.update(source);
    short(hash.finalize())
}

#[derive(Clone, Copy)]
struct Meta {
    size: u64,
    stamp: u64,
}

#[derive(Default)]
struct Index {
    entries: HashMap<Key, Meta>,
    /// Oldest first.
    order: BTreeMap<u64, Key>,
    total: u64,
    next: u64,
}

impl Index {
    fn insert(&mut self, key: Key, size: u64) {
        self.remove(&key);
        self.next += 1;
        self.entries.insert(key, Meta { size, stamp: self.next });
        self.order.insert(self.next, key);
        self.total += size;
    }

    fn remove(&mut self, key: &Key) -> Option<u64> {
        let meta = self.entries.remove(key)?;
        self.order.remove(&meta.stamp);
        self.total -= meta.size;
        Some(meta.size)
    }

    /// Marks an entry as the latest used.
    fn touch(&mut self, key: &Key) -> bool {
        let Some(meta) = self.entries.get_mut(key) else { return false };
        self.order.remove(&meta.stamp);
        self.next += 1;
        meta.stamp = self.next;
        self.order.insert(self.next, *key);
        true
    }

    fn oldest(&self) -> Option<Key> {
        self.order.values().next().copied()
    }
}

#[derive(Default)]
struct Queue {
    items: VecDeque<(Key, Vec<u8>)>,
    keys: HashSet<Key>,
    /// Entries served: the writer brings their files' dates up to date, so that the ones in use stay.
    touches: Vec<Key>,
    bytes: u64,
    /// The writer is writing an item.
    busy: bool,
}

/// Writes one entry's file; replaced by tests.
type Writer = Box<dyn Fn(&Path, &[u8]) -> std::io::Result<()> + Send + Sync>;

pub(crate) struct Cache {
    dir: PathBuf,
    cap: u64,
    stale_after: Duration,
    min_entry: std::sync::atomic::AtomicUsize,
    ready: AtomicBool,
    /// Cleared when the disk is full or writes keep failing.
    writing: AtomicBool,
    index: Mutex<Index>,
    queue: Mutex<Queue>,
    wake: Condvar,
    idle: Condvar,
    write_file: Writer,
    hits: AtomicU64,
    misses: AtomicU64,
    read_bytes: AtomicU64,
    written_bytes: AtomicU64,
    bad: AtomicU64,
    evicted: AtomicU64,
    unready: AtomicU64,
    not_stored: AtomicU64,
    write_errors: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Cache {
    /// Opens the cache of the decoder `version` under `dir`. The folder is read (and the folders of other
    /// decoders deleted) on a thread of its own; until then nothing is served or stored.
    pub(crate) fn open(dir: &Path, cap: u64, version: Key) -> Arc<Cache> {
        Cache::open_with(dir, cap, version, STALE_AFTER, Box::new(write_atomically))
    }

    fn open_with(dir: &Path, cap: u64, version: Key, stale_after: Duration, write_file: Writer) -> Arc<Cache> {
        let cache = Arc::new(Cache {
            dir: dir.join(format!("v{}", hex(&version[..8]))),
            cap,
            stale_after,
            min_entry: std::sync::atomic::AtomicUsize::new(MIN_ENTRY),
            ready: AtomicBool::new(false),
            writing: AtomicBool::new(true),
            index: Mutex::new(Index::default()),
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            idle: Condvar::new(),
            write_file,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            read_bytes: AtomicU64::new(0),
            written_bytes: AtomicU64::new(0),
            bad: AtomicU64::new(0),
            evicted: AtomicU64::new(0),
            unready: AtomicU64::new(0),
            not_stored: AtomicU64::new(0),
            write_errors: AtomicU64::new(0),
        });
        let root = dir.to_path_buf();
        let thread = Arc::clone(&cache);
        let started = std::thread::Builder::new().name("bcpack cache".into()).spawn(move || {
            thread.scan(&root);
            thread.run();
        });
        if started.is_err() {
            tracing::warn!("bcpack cache: its thread did not start; the cache stays off");
        }
        cache
    }

    /// Deletes the folders of other decoders that nobody has used for a long time, then reads the entries
    /// of ours.
    fn scan(&self, root: &Path) {
        let ours = self.dir.file_name().map(|n| n.to_os_string());
        if let Ok(read) = std::fs::read_dir(root) {
            for entry in read.flatten() {
                let name = entry.file_name();
                let text = name.to_string_lossy();
                let is_version = text.len() == 17 && text.starts_with('v') && text[1..].bytes().all(|b| b.is_ascii_hexdigit());
                if is_version && Some(&name) != ours.as_ref() && entry.path().is_dir() && self.stale(&entry.path()) {
                    tracing::info!(dir = %text, "bcpack cache: an unused decoder's entries deleted");
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
        if let Err(error) = std::fs::create_dir_all(&self.dir) {
            tracing::warn!(dir = %self.dir.display(), %error, "bcpack cache: the folder cannot be made; nothing is stored or served");
            self.writing.store(false, Relaxed);
            return;
        }
        // Says that this folder is in use (its own date, the entries' dates are brought up to date apart).
        let _ = std::fs::File::create(self.dir.join(USED));
        let mut found = Vec::new();
        if let Ok(read) = std::fs::read_dir(&self.dir) {
            for entry in read.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with(".tmp") {
                    // Another process may be writing it.
                    if age(&path).is_some_and(|a| a >= TEMP_STALE) {
                        let _ = std::fs::remove_file(&path);
                    }
                    continue;
                }
                let Some(key) = name.strip_suffix(".bin").and_then(parse_key) else { continue };
                let Ok(meta) = entry.metadata() else { continue };
                let size = meta.len();
                if size < HEADER as u64 {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                found.push((meta.modified().ok(), key, size));
            }
        }
        // The oldest first.
        found.sort_by_key(|f| f.0);
        {
            let mut index = lock(&self.index);
            for (_, key, size) in found {
                index.insert(key, size);
            }
            self.evict(&mut index);
        }
        self.ready.store(true, Relaxed);
    }

    /// Whether nobody has used a decoder's folder for [`STALE_AFTER`]: by the later of its own date and
    /// that of the file its users write when they open it.
    fn stale(&self, dir: &Path) -> bool {
        let used = age(&dir.join(USED));
        let own = age(dir);
        match (used, own) {
            (Some(a), Some(b)) => a.min(b) >= self.stale_after,
            (Some(a), None) | (None, Some(a)) => a >= self.stale_after,
            (None, None) => false,
        }
    }

    fn path(&self, key: &Key) -> PathBuf {
        self.dir.join(format!("{}.bin", hex(key)))
    }

    /// Removes the oldest entries until the folder is within its size.
    fn evict(&self, index: &mut Index) {
        while index.total > self.cap {
            let Some(key) = index.oldest() else { break };
            index.remove(&key);
            let _ = std::fs::remove_file(self.path(&key));
            self.evicted.fetch_add(1, Relaxed);
        }
    }

    /// Reads the entry of `key`, of `len` bytes, into `scratch` if there is one that checks out. It is
    /// read and checked in `scratch` (the caller's own memory), not in the title's destination: that
    /// can be write-combined, slow to read back, and must never hold an entry that fails. A corrupt
    /// entry is deleted.
    pub(crate) fn get_into(&self, key: &Key, scratch: &mut Vec<u8>, len: usize) -> bool {
        if !self.ready.load(Relaxed) {
            self.unready.fetch_add(1, Relaxed);
            return false;
        }
        if !lock(&self.index).touch(key) {
            self.misses.fetch_add(1, Relaxed);
            return false;
        }
        scratch.clear();
        scratch.resize(len, 0);
        match self.read(key, scratch) {
            Ok(()) => {
                self.hits.fetch_add(1, Relaxed);
                self.read_bytes.fetch_add(len as u64, Relaxed);
                let mut queue = lock(&self.queue);
                if queue.touches.len() < MAX_TOUCHES {
                    queue.touches.push(*key);
                    drop(queue);
                    self.wake.notify_one();
                }
                true
            }
            Err(error) => {
                tracing::debug!(%error, "bcpack cache: an entry is unusable; deleted");
                self.bad.fetch_add(1, Relaxed);
                self.misses.fetch_add(1, Relaxed);
                lock(&self.index).remove(key);
                let _ = std::fs::remove_file(self.path(key));
                false
            }
        }
    }

    /// Whether a result of `len` bytes is worth a lookup and a file.
    pub(crate) fn worth(&self, len: usize) -> bool {
        len >= self.min_entry.load(Relaxed)
    }

    /// For tests: every size is worth it.
    #[cfg(test)]
    pub(crate) fn allow_small(&self) {
        self.min_entry.store(0, Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn hits(&self) -> u64 {
        self.hits.load(Relaxed)
    }

    /// For tests: flips a byte of the data of every stored entry.
    #[cfg(test)]
    pub(crate) fn damage_all(&self) {
        for entry in std::fs::read_dir(&self.dir).unwrap().flatten() {
            if entry.file_name().to_string_lossy().ends_with(".bin") {
                let mut file = std::fs::read(entry.path()).unwrap();
                *file.last_mut().unwrap() ^= 0x55;
                std::fs::write(entry.path(), file).unwrap();
            }
        }
    }

    /// For tests: the entry into `out`.
    #[cfg(test)]
    fn get(&self, key: &Key, out: &mut [u8]) -> bool {
        let mut scratch = Vec::new();
        let hit = self.get_into(key, &mut scratch, out.len());
        if hit {
            out.copy_from_slice(&scratch);
        }
        hit
    }

    fn read(&self, key: &Key, out: &mut [u8]) -> std::io::Result<()> {
        let bad = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string());
        let mut file = std::fs::File::open(self.path(key))?;
        if file.metadata()?.len() != (HEADER + out.len()) as u64 {
            return Err(bad("size"));
        }
        let mut head = [0u8; HEADER];
        file.read_exact(&mut head)?;
        let len = u64::from_le_bytes(head[8..16].try_into().unwrap_or_default());
        if head[..4] != MAGIC || head[4..8] != FORMAT.to_le_bytes() || len != out.len() as u64 {
            return Err(bad("header"));
        }
        file.read_exact(out)?;
        if head[16..24] != data_hash(out) {
            return Err(bad("hash"));
        }
        Ok(())
    }

    /// Queues `bytes` (taken, not copied) as the entry of `key`, unless it is stored or queued already,
    /// the cache has stopped writing, or the queue is full.
    pub(crate) fn put(&self, key: &Key, bytes: Vec<u8>) {
        if !self.worth(bytes.len()) || bytes.len() as u64 > self.cap || !self.ready.load(Relaxed) || !self.writing.load(Relaxed) {
            return;
        }
        if lock(&self.index).entries.contains_key(key) {
            return;
        }
        let mut queue = lock(&self.queue);
        if queue.keys.contains(key) {
            return;
        }
        if queue.bytes + bytes.len() as u64 > QUEUE_BYTES {
            self.not_stored.fetch_add(1, Relaxed);
            return;
        }
        queue.bytes += bytes.len() as u64;
        queue.keys.insert(*key);
        queue.items.push_back((*key, bytes));
        drop(queue);
        self.wake.notify_one();
    }

    /// The writer: takes queued entries one at a time and says what the cache did every few seconds.
    fn run(&self) {
        let mut reported = (Report::default(), None);
        let mut errors_in_a_row = 0;
        loop {
            let (item, touches) = {
                let mut queue = lock(&self.queue);
                queue.busy = false;
                if queue.items.is_empty() && queue.touches.is_empty() {
                    self.idle.notify_all();
                    let (guard, _) = self.wake.wait_timeout(queue, REPORT_EVERY).unwrap_or_else(|e| e.into_inner());
                    queue = guard;
                }
                let touches = std::mem::take(&mut queue.touches);
                let item = queue.items.pop_front();
                // The dates are written after the lock is let go: settle() must wait for them too.
                queue.busy = item.is_some() || !touches.is_empty();
                (item, touches)
            };
            for key in &touches {
                // The date of use, which the next run orders the entries by.
                let _ = std::fs::OpenOptions::new()
                    .write(true)
                    .open(self.path(key))
                    .and_then(|f| f.set_modified(std::time::SystemTime::now()));
            }
            let Some((key, bytes)) = item else {
                self.report(&mut reported);
                continue;
            };
            if self.writing.load(Relaxed) {
                match self.store(&key, &bytes) {
                    Ok(()) => errors_in_a_row = 0,
                    Err(error) if is_disk_full(&error) => {
                        self.writing.store(false, Relaxed);
                        tracing::warn!(%error, "bcpack cache: the disk is full; nothing more is stored this run");
                    }
                    Err(error) => {
                        errors_in_a_row += 1;
                        self.write_errors.fetch_add(1, Relaxed);
                        tracing::debug!(%error, "bcpack cache: an entry was not written");
                        if errors_in_a_row >= MAX_ERRORS {
                            self.writing.store(false, Relaxed);
                            tracing::warn!(%error, "bcpack cache: writes keep failing; nothing more is stored this run");
                        }
                    }
                }
            }
            let mut queue = lock(&self.queue);
            queue.keys.remove(&key);
            queue.bytes -= bytes.len() as u64;
            drop(queue);
            self.report(&mut reported);
        }
    }

    fn store(&self, key: &Key, bytes: &[u8]) -> std::io::Result<()> {
        let mut file = Vec::with_capacity(HEADER + bytes.len());
        file.extend_from_slice(&MAGIC);
        file.extend_from_slice(&FORMAT.to_le_bytes());
        file.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        file.extend_from_slice(&data_hash(bytes));
        file.extend_from_slice(bytes);
        (self.write_file)(&self.path(key), &file)?;
        self.written_bytes.fetch_add(file.len() as u64, Relaxed);
        let mut index = lock(&self.index);
        index.insert(*key, file.len() as u64);
        self.evict(&mut index);
        Ok(())
    }

    /// Waits until the folder is read and the queue written. For tests.
    #[cfg(test)]
    pub(crate) fn settle(&self) {
        while !self.ready.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut queue = lock(&self.queue);
        while !queue.items.is_empty() || !queue.touches.is_empty() || queue.busy {
            queue = self.idle.wait_timeout(queue, Duration::from_millis(5)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn report(&self, last: &mut (Report, Option<std::time::Instant>)) {
        let now = Report {
            hits: self.hits.load(Relaxed),
            misses: self.misses.load(Relaxed),
            written: self.written_bytes.load(Relaxed),
        };
        if now == last.0 || last.1.is_some_and(|t| t.elapsed() < REPORT_EVERY) {
            return;
        }
        let (entries, total) = {
            let index = lock(&self.index);
            (index.entries.len(), index.total)
        };
        tracing::info!(
            hits = now.hits,
            misses = now.misses,
            read_mb = self.read_bytes.load(Relaxed) >> 20,
            written_mb = now.written >> 20,
            cache_mb = total >> 20,
            cap_mb = self.cap >> 20,
            entries,
            bad = self.bad.load(Relaxed),
            evicted = self.evicted.load(Relaxed),
            not_ready = self.unready.load(Relaxed),
            not_stored = self.not_stored.load(Relaxed),
            write_errors = self.write_errors.load(Relaxed),
            writing = self.writing.load(Relaxed),
            "bcpack cache"
        );
        *last = (now, Some(std::time::Instant::now()));
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
struct Report {
    hits: u64,
    misses: u64,
    written: u64,
}

/// How long ago a file or folder was modified.
fn age(path: &Path) -> Option<Duration> {
    std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

fn data_hash(bytes: &[u8]) -> [u8; 8] {
    short(blake3::hash(bytes))
}

fn parse_key(name: &str) -> Option<Key> {
    if name.len() != 32 || !name.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0; 16];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&name[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(key)
}

/// `ERROR_DISK_FULL`, `ERROR_HANDLE_DISK_FULL` or `ERROR_NOT_ENOUGH_QUOTA`.
fn is_disk_full(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::StorageFull || matches!(error.raw_os_error(), Some(112 | 39 | 1816))
}

/// Writes `bytes` to `path` through a temporary name next to it, then renames it into place.
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Named for this process and this write, so that two processes on one folder never share one.
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), WRITES.fetch_add(1, Relaxed)));
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: Key = [7; 16];

    /// Data made by hand: not the title's.
    fn bytes(seed: u8, len: usize) -> Vec<u8> {
        (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }

    fn key_of(n: u8) -> Key {
        key(&V, 2, 0, 1 << 16, &[n; 40])
    }

    #[test]
    fn settings_are_off_unless_asked() {
        assert_eq!(settings_from(None, Some("4")), None);
        assert_eq!(settings_from(Some("0"), None), None);
        assert_eq!(settings_from(Some("1"), None), Some(8 << 30));
        assert_eq!(settings_from(Some("1"), Some("2")), Some(2 << 30));
        assert_eq!(settings_from(Some("1"), Some("0")), Some(8 << 30));
        assert_eq!(settings_from(Some("1"), Some("many")), Some(8 << 30));
    }

    #[test]
    fn the_key_follows_every_part_of_what_decides_the_bytes() {
        let base = key(&V, 2, 0, 100, b"abc");
        assert_eq!(base, key(&V, 2, 0, 100, b"abc"));
        assert_ne!(base, key(&[8; 16], 2, 0, 100, b"abc"));
        assert_ne!(base, key(&V, 3, 0, 100, b"abc"));
        assert_ne!(base, key(&V, 2, 1, 100, b"abc"));
        assert_ne!(base, key(&V, 2, 0, 101, b"abc"));
        assert_ne!(base, key(&V, 2, 0, 100, b"abd"));
        assert_eq!(decoder_version(), decoder_version());
    }

    #[test]
    fn an_entry_comes_back_as_it_went() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(1, 100_000);
        {
            let cache = Cache::open(dir.path(), 1 << 30, V);
            cache.settle();
            let mut out = vec![0; data.len()];
            assert!(!cache.get(&key_of(1), &mut out));
            cache.put(&key_of(1), data.clone());
            cache.settle();
            assert!(cache.get(&key_of(1), &mut out));
            assert_eq!(out, data);
        }
        // Another run finds it.
        let cache = Cache::open(dir.path(), 1 << 30, V);
        cache.settle();
        let mut out = vec![0; data.len()];
        assert!(cache.get(&key_of(1), &mut out));
        assert_eq!(out, data);
        assert_eq!(cache.hits.load(Relaxed), 1);
        assert_eq!(cache.read_bytes.load(Relaxed), data.len() as u64);
        // Not a different size.
        let mut other = vec![0; data.len() + 1];
        assert!(!cache.get(&key_of(1), &mut other));
    }

    #[test]
    fn small_results_are_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path(), 1 << 30, V);
        cache.settle();
        cache.put(&key_of(1), bytes(1, MIN_ENTRY - 1));
        cache.settle();
        assert_eq!(lock(&cache.index).entries.len(), 0);
    }

    fn entry_path(cache: &Cache, key: &Key) -> PathBuf {
        cache.path(key)
    }

    #[test]
    fn a_corrupt_entry_is_dropped_and_never_served() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(2, 50_000);
        let cache = Cache::open(dir.path(), 1 << 30, V);
        cache.settle();
        for n in 1..=4 {
            cache.put(&key_of(n), data.clone());
        }
        cache.settle();
        // 1: a flipped byte of data; 2: cut short; 3: a bad header; 4: untouched.
        let flip = |n: u8, at: usize| {
            let path = entry_path(&cache, &key_of(n));
            let mut file = std::fs::read(&path).unwrap();
            file[at] ^= 0x55;
            std::fs::write(path, file).unwrap();
        };
        flip(1, HEADER + 777);
        let path = entry_path(&cache, &key_of(2));
        let file = std::fs::read(&path).unwrap();
        std::fs::write(&path, &file[..file.len() - 1]).unwrap();
        flip(3, 0);
        let mut out = vec![0; data.len()];
        for n in 1..=3 {
            assert!(!cache.get(&key_of(n), &mut out), "entry {n} must not be served");
            assert!(!entry_path(&cache, &key_of(n)).exists(), "entry {n} must be deleted");
        }
        assert!(cache.get(&key_of(4), &mut out));
        assert_eq!(out, data);
        assert_eq!(cache.bad.load(Relaxed), 3);
        assert_eq!(lock(&cache.index).entries.len(), 1);
        assert_eq!(lock(&cache.index).total, (HEADER + data.len()) as u64);
    }

    #[test]
    fn the_oldest_entries_go_when_the_folder_is_over_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(3, 100_000);
        let one = (HEADER + data.len()) as u64;
        let cache = Cache::open(dir.path(), one * 3, V);
        cache.settle();
        for n in 1..=3 {
            cache.put(&key_of(n), data.clone());
            cache.settle();
        }
        // 1 is used again: 2 is now the oldest.
        let mut out = vec![0; data.len()];
        assert!(cache.get(&key_of(1), &mut out));
        cache.put(&key_of(4), data.clone());
        cache.settle();
        assert!(!entry_path(&cache, &key_of(2)).exists());
        for n in [1, 3, 4] {
            assert!(entry_path(&cache, &key_of(n)).exists(), "entry {n} stays");
        }
        assert_eq!(lock(&cache.index).total, one * 3);
        assert_eq!(cache.evicted.load(Relaxed), 1);
        // A smaller cap on the next run trims the folder when it is read.
        drop(cache);
        let cache = Cache::open(dir.path(), one, V);
        cache.settle();
        assert_eq!(lock(&cache.index).entries.len(), 1);
        assert!(lock(&cache.index).total <= one);
    }

    /// Opens a decoder's folder with a file or two, as an earlier run would have left it.
    fn left_by(root: &Path, version: Key, data: &[u8]) -> PathBuf {
        let old = Cache::open(root, 1 << 30, version);
        old.settle();
        old.put(&key_of(1), data.to_vec());
        old.settle();
        old.dir.clone()
    }

    #[test]
    fn another_decoder_ignores_the_old_entries_and_keeps_them_while_they_are_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(4, 50_000);
        let old_dir = left_by(dir.path(), [1; 16], &data);
        let new = Cache::open(dir.path(), 1 << 30, [2; 16]);
        new.settle();
        let mut out = vec![0; data.len()];
        assert!(!new.get(&key_of(1), &mut out));
        // A release and a beta on one data folder do not empty each other.
        assert!(old_dir.exists());
        assert!(old_dir.join(USED).exists());
    }

    #[test]
    fn a_decoder_folder_nobody_has_used_for_long_is_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(4, 50_000);
        let old_dir = left_by(dir.path(), [1; 16], &data);
        let new = Cache::open_with(dir.path(), 1 << 30, [2; 16], Duration::ZERO, Box::new(write_atomically));
        new.settle();
        assert!(!old_dir.exists());
        assert!(new.dir.exists());
    }

    #[test]
    fn a_young_temporary_file_is_left_to_its_writer_and_an_old_one_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path(), 1 << 30, V);
        cache.settle();
        let folder = cache.dir.clone();
        drop(cache);
        let young = folder.join(format!("{}.1.2.tmp", hex(&key_of(8))));
        let old = folder.join(format!("{}.3.4.tmp", hex(&key_of(9))));
        std::fs::write(&young, bytes(1, 1000)).unwrap();
        std::fs::write(&old, bytes(1, 1000)).unwrap();
        let long_ago = std::time::SystemTime::now() - TEMP_STALE - Duration::from_secs(60);
        std::fs::OpenOptions::new().write(true).open(&old).unwrap().set_modified(long_ago).unwrap();
        let cache = Cache::open(dir.path(), 1 << 30, V);
        cache.settle();
        assert!(young.exists());
        assert!(!old.exists());
        assert_eq!(lock(&cache.index).entries.len(), 0);
    }

    #[test]
    fn two_processes_on_one_folder_do_not_break_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(8, 30_000);
        let (a, b) = (Cache::open(dir.path(), 1 << 30, V), Cache::open(dir.path(), 1 << 30, V));
        a.settle();
        b.settle();
        for n in 1..=20 {
            a.put(&key_of(n), data.clone());
            b.put(&key_of(n), data.clone());
        }
        a.settle();
        b.settle();
        let c = Cache::open(dir.path(), 1 << 30, V);
        c.settle();
        let mut out = vec![0; data.len()];
        for n in 1..=20 {
            assert!(c.get(&key_of(n), &mut out), "entry {n}");
            assert_eq!(out, data);
        }
        let temps = std::fs::read_dir(&c.dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(temps, 0);
        assert_eq!(a.write_errors.load(Relaxed) + b.write_errors.load(Relaxed), 0);
    }

    #[test]
    fn a_hit_brings_the_files_date_up_so_that_the_next_run_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(9, 30_000);
        let one = (HEADER + data.len()) as u64;
        let cache = Cache::open(dir.path(), 1 << 30, V);
        cache.settle();
        for n in 1..=2 {
            cache.put(&key_of(n), data.clone());
            cache.settle();
        }
        // Both look a week old; entry 1 is then used.
        let week_ago = std::time::SystemTime::now() - Duration::from_secs(7 * 24 * 3600);
        for n in 1..=2 {
            let f = std::fs::OpenOptions::new().write(true).open(cache.path(&key_of(n))).unwrap();
            f.set_modified(week_ago + Duration::from_secs(n.into())).unwrap();
        }
        let mut out = vec![0; data.len()];
        assert!(cache.get(&key_of(1), &mut out));
        cache.settle();
        assert!(age(&cache.path(&key_of(1))).unwrap() < Duration::from_secs(3600));
        drop(cache);
        // The next run has room for one: entry 2, the one not used, goes.
        let cache = Cache::open(dir.path(), one, V);
        cache.settle();
        assert!(cache.path(&key_of(1)).exists());
        assert!(!cache.path(&key_of(2)).exists());
    }

    #[test]
    fn a_full_disk_stops_the_writes_and_nothing_breaks() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(5, 50_000);
        let calls = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&calls);
        let cache = Cache::open_with(
            dir.path(),
            1 << 30,
            V,
            STALE_AFTER,
            Box::new(move |path, bytes| {
                // The first entry fits; then the disk is full.
                if counted.fetch_add(1, Relaxed) == 0 {
                    write_atomically(path, bytes)
                } else {
                    Err(std::io::Error::from_raw_os_error(112))
                }
            }),
        );
        cache.settle();
        for n in 1..=5 {
            cache.put(&key_of(n), data.clone());
            cache.settle();
        }
        assert!(!cache.writing.load(Relaxed));
        // One failed write, then the rest are not tried.
        assert_eq!(calls.load(Relaxed), 2);
        let mut out = vec![0; data.len()];
        assert!(cache.get(&key_of(1), &mut out), "what was stored still serves");
        assert!(!cache.get(&key_of(2), &mut out));
        assert_eq!(lock(&cache.index).entries.len(), 1);
    }

    #[test]
    fn other_write_errors_skip_the_entry_and_stop_after_a_run_of_them() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(6, 20_000);
        let cache = Cache::open_with(
            dir.path(),
            1 << 30,
            V,
            STALE_AFTER,
            Box::new(|_, _| Err(std::io::Error::from_raw_os_error(5))),
        );
        cache.settle();
        for n in 0..u8::try_from(MAX_ERRORS).unwrap() {
            assert!(cache.writing.load(Relaxed));
            cache.put(&key_of(n), data.clone());
            cache.settle();
        }
        assert!(!cache.writing.load(Relaxed));
        assert_eq!(cache.write_errors.load(Relaxed), u64::from(MAX_ERRORS));
    }

    #[test]
    fn a_queue_over_its_bytes_does_not_store_more() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path(), 1 << 40, V);
        cache.settle();
        // Hold the writer's side: fill the queue's count by hand.
        lock(&cache.queue).bytes = QUEUE_BYTES - 10;
        cache.put(&key_of(1), bytes(1, 20_000));
        assert_eq!(cache.not_stored.load(Relaxed), 1);
        assert!(lock(&cache.queue).items.is_empty());
        lock(&cache.queue).bytes = 0;
    }

    #[test]
    fn the_same_entry_is_not_queued_twice() {
        let dir = tempfile::tempdir().unwrap();
        let data = bytes(7, 20_000);
        let cache = Cache::open(dir.path(), 1 << 30, V);
        cache.settle();
        cache.put(&key_of(1), data.clone());
        cache.put(&key_of(1), data.clone());
        cache.settle();
        cache.put(&key_of(1), data.clone());
        cache.settle();
        assert_eq!(cache.written_bytes.load(Relaxed), (HEADER + data.len()) as u64);
    }
}
