// Mandy's `crates/leonida-gpu/src/pipeline/blobs.rs`, as it was before the fork (tag avant-fork-0912).
//! Compiled host pipelines kept on disk one file each: the driver's own blob
//! of a pipeline (`ID3D12PipelineState::GetCachedBlob`), handed back to the
//! driver when the same pipeline is made again (`CachedPSO`, a
//! `D3D12_CACHED_PIPELINE_STATE`). This store is where the named host
//! pipelines are kept ([`super::library`] names them). A first run with no
//! blob folder yet fills it (the writer makes the folders).
//!
//! Why: the D3D12 pipeline library earlier builds kept them in was one file
//! written whole at every save (1.3 GB and more), so it was not written
//! while the title ran once it was large, and a run that ended badly lost
//! every pipeline it compiled; its mapped pages read as zeros after a
//! replace took three runs' devices (72, 73, 82). A blob is written once, by itself,
//! shortly after its pipeline is made, and nothing written is written again
//! unless the driver refused it. The driver's own cache on disk (DXCache) is
//! left as it is, beside this one.
//!
//! - Names: [`super::library::name`], static samplers
//!   included: on NVIDIA a pipeline with static samplers is kept only under
//!   a name that holds their places, or not at all ([`super::places`]). A
//!   blob is handed back as it was stored ([`super::library::allows_static_samplers`]).
//! - Files: under the cache folder, in a folder for the card and the driver
//!   ([`BlobScope::folder`]), then a folder for the name's first two hex
//!   digits, then `<name>.pso`. Each file is [`TAG`], the blob's length (u64,
//!   little-endian) and the first 16 bytes of its blake3 hash, then the
//!   blob. A file cut short, of another tag, length or hash is damaged: it is
//!   taken as absent and written again.
//! - The driver refuses a blob of another adapter or driver
//!   (`D3D12_ERROR_ADAPTER_NOT_FOUND`, `D3D12_ERROR_DRIVER_VERSION_MISMATCH`)
//!   or of another description (`E_INVALIDARG`): the pipeline is then made
//!   without it and its file replaced. The folder per card and driver keeps
//!   that rare: a driver update starts a new folder.
//! - One writer thread, below normal priority, fed by a channel, writes each
//!   file to a temporary name beside it and renames it: a file under a
//!   pipeline's name is always whole. Until it is written a blob stays in a
//!   map ([`Store`]) so a second making in the same run finds it; the map's
//!   lock is held for a lookup, an insert or a removal, never over the disk.
//!   What the writer has not written when the process is killed is made
//!   again by the next run; a save waits for the writer ([`flush`]).
//! - What waits for the writer is bounded ([`QUEUED_MOST`] bytes): past it a
//!   blob is not kept this run (counted), and the creating thread does not
//!   wait. A temporary file of another process (one that ended while
//!   writing) is removed when the store opens.
//! - Each blob written adds a line to [`INDEX`] in its folder: its name, a
//!   hash of its kind and shaders ([`super::library::shape`]) and the
//!   process. The end of a run tells from it how many of the run's misses
//!   have the same kind and shaders kept by an earlier run under another
//!   name (a name that moved between runs, or the same shaders in another
//!   state).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The card and driver a blob was made by: blobs of each are kept in a folder
/// of their own ([`crate::host::Host::pipeline_identity`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlobScope {
    pub(crate) description: String,
    pub(crate) vendor: u32,
    pub(crate) device: u32,
    pub(crate) subsystem: u32,
    pub(crate) revision: u32,
    /// The driver's version as the system counts it (`CheckInterfaceSupport`).
    pub(crate) driver: u64,
}

impl BlobScope {
    /// `blobs-<vendor>-<device>-<driver>-<hash>`: the ids and the driver's
    /// version to be read by a person, and a hash of all of it (the
    /// description, subsystem and revision included) to tell apart two cards
    /// of one model and make.
    pub(crate) fn folder(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(self.description.as_bytes());
        for word in [self.vendor, self.device, self.subsystem, self.revision] {
            h.update(&word.to_le_bytes());
        }
        h.update(&self.driver.to_le_bytes());
        let hash = &h.finalize().to_hex()[..12];
        format!("blobs-{:04x}-{:04x}-{:016x}-{hash}", self.vendor, self.device, self.driver)
    }
}

/// The first bytes of every blob file.
const TAG: [u8; 8] = *b"LEONPSO1";
/// The bytes before the blob: [`TAG`], its length, the start of its hash.
const HEAD: usize = 8 + 8 + 16;

/// A blob file's bytes: the head, then `blob`.
fn file_bytes(blob: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEAD + blob.len());
    bytes.extend_from_slice(&TAG);
    bytes.extend_from_slice(&(blob.len() as u64).to_le_bytes());
    bytes.extend_from_slice(&blake3::hash(blob).as_bytes()[..16]);
    bytes.extend_from_slice(blob);
    bytes
}

/// The blob in a file's `bytes`; `None` when the file is damaged.
fn blob_in(bytes: &[u8]) -> Option<&[u8]> {
    let (head, blob) = bytes.split_at_checked(HEAD)?;
    let len = u64::from_le_bytes(head[8..16].try_into().ok()?);
    (head[..8] == TAG && len == blob.len() as u64 && !blob.is_empty() && head[16..] == blake3::hash(blob).as_bytes()[..16])
        .then_some(blob)
}

/// The file in a blob folder that lists the blobs written there: one line
/// each, `<name> <shape> <process>`.
pub(super) const INDEX: &str = "names.txt";

/// The bytes of blobs waiting for the writer, at most: past it a blob is not
/// kept this run.
const QUEUED_MOST: u64 = 256 << 20;

/// The file of the pipeline named `name` under `dir`.
fn file_of(dir: &Path, name: &str) -> PathBuf {
    let fan = name.get(..2).unwrap_or("__");
    dir.join(fan).join(format!("{name}.pso"))
}

/// What [`Store::read`] found under a name.
pub(super) enum Found {
    Blob(Arc<[u8]>),
    Absent,
    /// A file that is not whole ([`blob_in`]), or could not be read.
    Damaged,
}

type Waiting = Mutex<HashMap<String, Arc<[u8]>>>;

/// Leonida: the prints of the blobs written, by name ([`Store::written_prints`]): read from
/// [`INDEX`] on a thread of its own when the store opens ([`read_index`]), never on the thread
/// of a refusal, and kept up by the writer.
#[derive(Default)]
struct Written {
    /// Whether the reading of the index is over.
    read: bool,
    /// By name; `None`: written without prints since (unknown).
    prints: HashMap<String, Option<Prints>>,
}

/// Leonida: [`Written`], and what tells a refusal that came first that its reading is over.
type WrittenIndex = (Mutex<Written>, std::sync::Condvar);

/// Leonida: how long a refusal waits for the index's reading that began when the store opened,
/// at most: past it, its prints at the writing are unknown.
const INDEX_WAIT: Duration = Duration::from_secs(5);

/// Leonida: reads the prints in `dir`'s [`INDEX`] into `written`, on a thread of its own; the
/// reading is over (and none read) if no thread can be made, or if it ends early.
fn read_index(dir: PathBuf, written: Arc<WrittenIndex>) {
    /// Marks the reading over however the thread ends.
    struct Over(Arc<WrittenIndex>);
    impl Drop for Over {
        fn drop(&mut self) {
            done_reading(&self.0, HashMap::new());
        }
    }
    let marked = written.clone();
    let spawned = std::thread::Builder::new()
        .name("leonida-pipeline-blobs-index".into())
        .spawn(move || {
            let over = Over(written);
            let text = std::fs::read_to_string(dir.join(INDEX)).unwrap_or_default();
            done_reading(&over.0, written_prints_in(&text));
        });
    if spawned.is_err() {
        done_reading(&marked, HashMap::new());
    }
}

/// Leonida: adds the prints `read` from the index under what the writer told meanwhile (which
/// is newer), and marks the reading over.
fn done_reading(written: &WrittenIndex, read: HashMap<String, Option<Prints>>) {
    let (lock, over) = written;
    let mut written = lock.lock().unwrap_or_else(|e| e.into_inner());
    for (name, prints) in read {
        // A line without prints, or of another version: unknown, the same as no line.
        if let Some(prints) = prints {
            written.prints.entry(name).or_insert(Some(prints));
        }
    }
    written.read = true;
    over.notify_all();
}

/// The blobs of one card and driver.
pub(crate) struct Store {
    /// Their folder; `None`: kept in this process only (no cache folder, or
    /// the card or driver is not known).
    dir: Option<PathBuf>,
    /// Blobs not written yet (all of them without a folder), by name.
    waiting: Arc<Waiting>,
    written: Arc<WrittenIndex>,
}

impl Store {
    pub(super) fn new(dir: Option<PathBuf>) -> Store {
        let written: Arc<WrittenIndex> = Arc::default();
        match &dir {
            Some(dir) => read_index(dir.clone(), written.clone()),
            None => done_reading(&written, HashMap::new()),
        }
        Store {
            dir,
            waiting: Arc::default(),
            written,
        }
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<[u8]>>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether a blob is kept under `name`: waiting, or a file there. The
    /// file is not read (a damaged one counts): for `leonida warm`, which
    /// passes over what is kept.
    pub(super) fn has(&self, name: &str) -> bool {
        self.waiting().contains_key(name)
            || self.dir.as_ref().is_some_and(|dir| {
                std::fs::metadata(file_of(dir, name)).is_ok_and(|m| m.is_file() && m.len() > HEAD as u64)
            })
    }

    /// The blob kept under `name`.
    pub(super) fn read(&self, name: &str) -> Found {
        if let Some(blob) = self.waiting().get(name) {
            return Found::Blob(blob.clone());
        }
        let Some(dir) = &self.dir else { return Found::Absent };
        let began = Instant::now();
        let found = match std::fs::read(file_of(dir, name)) {
            Ok(bytes) => blob_in(&bytes).map_or(Found::Damaged, |blob| Found::Blob(Arc::from(blob))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Found::Absent,
            Err(_) => Found::Damaged,
        };
        STATS.read.add(began.elapsed());
        found
    }

    /// Keeps `blob` under `name`: waiting in the map, and handed to the
    /// writer if there is a folder. `replace`: the file there was refused by
    /// the driver or damaged, and is written over; otherwise a file there is
    /// left as it is. `shape`: for [`INDEX`], and `prints` (Leonida) with it.
    /// False if it is not kept: the writer has [`QUEUED_MOST`] bytes waiting
    /// already (counted).
    pub(super) fn keep(
        &self,
        name: &str,
        blob: Arc<[u8]>,
        replace: bool,
        shape: Option<[u8; 16]>,
        prints: Option<Prints>,
    ) -> bool {
        let mut waiting = self.waiting();
        if !replace && waiting.contains_key(name) {
            return true;
        }
        let Some(dir) = &self.dir else {
            waiting.insert(name.to_owned(), blob);
            return true;
        };
        let len = blob.len() as u64;
        if STATS.queued_bytes.fetch_add(len, Ordering::Relaxed) + len > QUEUED_MOST {
            STATS.queued_bytes.fetch_sub(len, Ordering::Relaxed);
            if STATS.not_kept.fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!(most_mb = QUEUED_MOST >> 20, "pipeline blobs: the writer is behind: blobs are not kept this run until it catches up (counted in the summary)");
            }
            return false;
        }
        waiting.insert(name.to_owned(), blob.clone());
        let queued = STATS.queued.fetch_add(1, Ordering::Relaxed) + 1;
        STATS.queued_most.fetch_max(queued, Ordering::Relaxed);
        let job = Job {
            dir: dir.clone(),
            name: name.to_owned(),
            blob,
            replace,
            shape,
            prints,
            waiting: self.waiting.clone(),
            written: self.written.clone(),
        };
        if !send(job) {
            waiting.remove(name);
            STATS.queued.fetch_sub(1, Ordering::Relaxed);
            STATS.queued_bytes.fetch_sub(len, Ordering::Relaxed);
        }
        true
    }

    /// Leonida: what was written ([`Written`]) once the index's reading is over, waiting for it
    /// `most` at most; `None` if it is not over by then.
    fn written(&self, most: Duration) -> Option<std::sync::MutexGuard<'_, Written>> {
        let (lock, over) = &*self.written;
        let began = Instant::now();
        let mut written = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !written.read {
            let left = most.saturating_sub(began.elapsed());
            if left.is_zero() {
                return None;
            }
            written = over
                .wait_timeout(written, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        Some(written)
    }

    /// Leonida: whether the index has been read ([`read_index`]), waiting `most` at most.
    #[cfg(test)]
    fn index_read(&self, most: Duration) -> bool {
        self.written(most).is_some()
    }

    /// Leonida: the prints of the blob kept under `name` as its making noted them ([`INDEX`]);
    /// `None` when not known: no folder, no line, the line of an older build or of another
    /// version of the prints, or the index not read within [`INDEX_WAIT`]. No file is read here:
    /// the index was read when the store opened, and the writer adds what it writes.
    pub(super) fn written_prints(&self, name: &str) -> Option<Prints> {
        self.written(INDEX_WAIT)?
            .prints
            .get(name)
            .copied()
            .flatten()
    }

    /// Of the misses' `(shape, name)`, how many have a blob of the same shape
    /// written by an earlier run ([`INDEX`]) under another name, and the first
    /// such pair (the miss's name, the other). `None` without a folder or an
    /// index.
    pub(super) fn kept_elsewhere(&self, misses: &[([u8; 16], String)]) -> Option<(usize, Option<(String, String)>)> {
        let text = std::fs::read_to_string(self.dir.as_ref()?.join(INDEX)).ok()?;
        Some(elsewhere(&text, &std::process::id().to_string(), misses))
    }
}

/// Of `misses`, how many have their shape under another name in the index
/// `text` on a line of another process than `me`, and the first such pair.
fn elsewhere(text: &str, me: &str, misses: &[([u8; 16], String)]) -> (usize, Option<(String, String)>) {
    let mut earlier: HashMap<&str, Vec<&str>> = HashMap::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        if let (Some(name), Some(shape), Some(of)) = (words.next(), words.next(), words.next())
            && of != me
        {
            earlier.entry(shape).or_default().push(name);
        }
    }
    let mut first = None;
    let n = misses
        .iter()
        .filter(|(shape, name)| {
            let other = earlier.get(hex(shape).as_str()).and_then(|names| names.iter().find(|n| **n != name.as_str()));
            if let Some(other) = other
                && first.is_none()
            {
                first = Some((name.clone(), (*other).to_owned()));
            }
            other.is_some()
        })
        .count();
    (n, first)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Removes under `dir` the temporary files ([`write`]) of other processes:
/// left by a run that ended while writing.
fn remove_temporaries(dir: &Path) {
    let mine = format!(".tmp-{}", std::process::id());
    let Ok(fans) = std::fs::read_dir(dir) else { return };
    let mut removed = 0u32;
    for fan in fans.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
        let Ok(files) = std::fs::read_dir(fan.path()) else { continue };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if name.contains(".pso.tmp-") && !name.ends_with(&mine) && std::fs::remove_file(file.path()).is_ok() {
                removed += 1;
            }
        }
    }
    if removed > 0 {
        tracing::info!(removed, "pipeline blobs: temporary files of earlier runs removed");
    }
}

/// Removes the blob folders beside `current` that the same card (same vendor and device in the name,
/// [`BlobScope::folder`]) left under an earlier driver: the driver's version is in the folder's name, so after an
/// update nothing reads them again (up to a gigabyte each). Another card's folders (another vendor or device) are
/// left. One line `info` with what was freed, one `warn` per folder that could not be removed. Gives the bytes freed.
fn remove_stale_folders(current: &Path) -> u64 {
    let (Some(cache), Some(name)) = (current.parent(), current.file_name().and_then(|n| n.to_str())) else { return 0 };
    let Some(mine) = folder_parts(name) else { return 0 };
    let Ok(entries) = std::fs::read_dir(cache) else { return 0 };
    let (mut freed, mut removed) = (0u64, 0usize);
    for entry in entries.flatten() {
        let other = entry.file_name();
        let Some(other) = other.to_str() else { continue };
        // Only a folder of the full form, of the same vendor and device, under another driver: Windows keeps one
        // driver per vendor, so another driver's folder is an earlier one. A folder of the same driver with another
        // hash is a second card of this model (another make, an external one): it is left.
        let stale = folder_parts(other).is_some_and(|(vendor, device, driver)| {
            vendor == mine.0 && device == mine.1 && driver != mine.2
        });
        if other == name || !stale || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let bytes = folder_bytes(&entry.path());
        match std::fs::remove_dir_all(entry.path()) {
            Ok(()) => {
                freed += bytes;
                removed += 1;
            }
            // Another instance started at the same time removed it first.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(error = %e, folder = other, mb = bytes >> 20, "pipeline blobs: an earlier driver's blob folder could not be removed (nothing reads it any more)"),
        }
    }
    if removed > 0 {
        tracing::info!(folders = removed, freed_mb = freed >> 20, "pipeline blobs: earlier drivers' blob folders of this card removed");
    }
    freed
}

/// The vendor, device and driver of a blob folder's name of the full form [`BlobScope::folder`] writes
/// (`blobs-<4 hex>-<4 hex>-<16 hex>-<12 hex>`); `None` for any other name (a copy made by hand, a file).
fn folder_parts(name: &str) -> Option<(&str, &str, &str)> {
    let hex = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit());
    let mut parts = name.split('-');
    let (Some("blobs"), Some(vendor), Some(device), Some(driver), Some(hash), None) =
        (parts.next(), parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    (hex(vendor, 4) && hex(device, 4) && hex(driver, 16) && hex(hash, 12)).then_some((vendor, device, driver))
}

fn folder_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| match e.file_type() {
                    Ok(t) if t.is_dir() => folder_bytes(&e.path()),
                    Ok(_) => e.metadata().map_or(0, |m| m.len()),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}

/// This run's store: `None` while there is no host device.
pub(super) fn store() -> Option<&'static Store> {
    static STORE: OnceLock<Option<Store>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let host = crate::host::host()?;
            let dir = super::library::folder().and_then(|cache| {
                let Some(scope) = host.pipeline_identity() else {
                    tracing::warn!("pipeline blobs: the card or its driver's version is not known: blobs are kept in this run only");
                    return None;
                };
                Some(cache.join(scope.folder()))
            });
            match &dir {
                Some(dir) => {
                    tracing::info!(folder = %dir.display(), "pipeline blobs: host pipelines are kept as blobs");
                    let dir = dir.clone();
                    let _ = std::thread::Builder::new().name("leonida-pipeline-blobs-tidy".into()).spawn(move || {
                        remove_temporaries(&dir);
                        remove_stale_folders(&dir);
                    });
                }
                None => tracing::info!("pipeline blobs: no cache folder: blobs are kept in this run only"),
            }
            Some(Store::new(dir))
        })
        .as_ref()
}

/// A blob for the writer.
struct Job {
    dir: PathBuf,
    name: String,
    blob: Arc<[u8]>,
    replace: bool,
    shape: Option<[u8; 16]>,
    prints: Option<Prints>,
    waiting: Arc<Waiting>,
    written: Arc<WrittenIndex>,
}

/// Hands `job` to the writer, started the first time; false if there is
/// none.
fn send(job: Job) -> bool {
    static WRITER: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (to, jobs) = std::sync::mpsc::channel::<Job>();
        let spawned = std::thread::Builder::new().name("leonida-pipeline-blobs".into()).spawn(move || {
            // Below the title's threads and the pipeline workers.
            // SAFETY: a plain call on this thread.
            unsafe {
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            for job in jobs {
                if write(&job.dir, &job.name, &job.blob, job.replace) {
                    if let Some(shape) = job.shape {
                        index(&job.dir, &job.name, &shape, job.prints);
                    }
                    // Leonida: the prints of the file now under the name (unknown without an index line).
                    let (written, _) = &*job.written;
                    written
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .prints
                        .insert(job.name.clone(), job.shape.and(job.prints));
                }
                {
                    let mut waiting = job.waiting.lock().unwrap_or_else(|e| e.into_inner());
                    // Unless a later blob took the name meanwhile (a replace).
                    if waiting.get(&job.name).is_some_and(|b| Arc::ptr_eq(b, &job.blob)) {
                        waiting.remove(&job.name);
                    }
                }
                STATS.queued_bytes.fetch_sub(job.blob.len() as u64, Ordering::Relaxed);
                STATS.queued.fetch_sub(1, Ordering::Relaxed);
            }
        });
        match spawned {
            Ok(_) => Some(Mutex::new(to)),
            Err(e) => {
                tracing::warn!(error = %e, "pipeline blobs: no writer thread: blobs are kept in this run only");
                None
            }
        }
    });
    writer.as_ref().is_some_and(|to| to.lock().unwrap_or_else(|e| e.into_inner()).send(job).is_ok())
}

/// Writes the blob file of `name` under `dir` (on the writer's thread): to a
/// temporary file, renamed over the name when whole. A file there already
/// is kept unless `replace`. Whether a file was written.
fn write(dir: &Path, name: &str, blob: &[u8], replace: bool) -> bool {
    let path = file_of(dir, name);
    if !replace && path.is_file() {
        STATS.there.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    let began = Instant::now();
    let mut tmp = path.clone().into_os_string();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let bytes = file_bytes(blob);
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&tmp, &bytes))
        .and_then(|()| std::fs::rename(&tmp, &path));
    STATS.write.add(began.elapsed());
    match written {
        Ok(()) => {
            STATS.written.fetch_add(1, Ordering::Relaxed);
            STATS.written_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            true
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            if STATS.write_failed.fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!(error = %e, file = %path.display(), "pipeline blobs: a blob was not written (the next run makes that pipeline again)");
            }
            false
        }
    }
}

/// Adds the line of the blob `name` of `shape` to [`INDEX`] under `dir` (on
/// the writer's thread): whole, at the file's end; with `prints` (Leonida,
/// [`index_line`]).
fn index(dir: &Path, name: &str, shape: &[u8; 16], prints: Option<Prints>) {
    use std::io::Write;
    let line = index_line(name, shape, std::process::id(), prints);
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(INDEX))
        .and_then(|mut file| file.write_all(line.as_bytes()));
}

/// Waits until the writer has written all it was given, `most` at most;
/// whether it has.
pub(crate) fn flush(most: Duration) -> bool {
    let began = Instant::now();
    loop {
        if STATS.queued.load(Ordering::Relaxed) == 0 {
            return true;
        }
        if began.elapsed() >= most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Times of something done many times: how many, their sum and the longest,
/// in microseconds.
pub(super) struct Timed([AtomicU64; 3]);

impl Timed {
    const fn new() -> Timed {
        Timed([const { AtomicU64::new(0) }; 3])
    }

    pub(super) fn add(&self, took: Duration) {
        let us = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
        self.0[0].fetch_add(1, Ordering::Relaxed);
        self.0[1].fetch_add(us, Ordering::Relaxed);
        self.0[2].fetch_max(us, Ordering::Relaxed);
    }

    fn text(&self) -> String {
        let n = self.0[0].load(Ordering::Relaxed);
        let ms = |i: usize| self.0[i].load(Ordering::Relaxed) as f64 / 1e3;
        let mean = if n == 0 { 0.0 } else { ms(1) / n as f64 };
        format!("{n} in {:.1} ms (mean {mean:.1}, longest {:.1})", ms(1), ms(2))
    }
}

/// What the store did since the start.
pub(super) struct Stats {
    /// Pipelines made from their blob, and made without one: no blob, a
    /// damaged file, or a blob the driver refused (the codes in `refused`).
    pub(super) with_blob: Timed,
    pub(super) without: Timed,
    pub(super) absent: AtomicU64,
    pub(super) damaged: AtomicU64,
    /// Pipelines the driver gave no blob for.
    pub(super) no_blob: AtomicU64,
    /// Pipelines `leonida warm` passed over: their blob is kept.
    pub(super) passed_over: AtomicU64,
    /// Files written, their bytes, writes that failed, and blobs whose file
    /// was there already.
    written: AtomicU64,
    written_bytes: AtomicU64,
    write_failed: AtomicU64,
    there: AtomicU64,
    /// Blobs given to the writer and not written yet, the most at once, their
    /// bytes, and blobs not kept because of those ([`QUEUED_MOST`]).
    queued: AtomicU64,
    queued_most: AtomicU64,
    queued_bytes: AtomicU64,
    not_kept: AtomicU64,
    read: Timed,
    write: Timed,
    pub(super) get_blob: Timed,
}

pub(super) static STATS: Stats = Stats {
    with_blob: Timed::new(),
    without: Timed::new(),
    absent: AtomicU64::new(0),
    damaged: AtomicU64::new(0),
    no_blob: AtomicU64::new(0),
    passed_over: AtomicU64::new(0),
    written: AtomicU64::new(0),
    written_bytes: AtomicU64::new(0),
    write_failed: AtomicU64::new(0),
    there: AtomicU64::new(0),
    queued: AtomicU64::new(0),
    queued_most: AtomicU64::new(0),
    queued_bytes: AtomicU64::new(0),
    not_kept: AtomicU64::new(0),
    read: Timed::new(),
    write: Timed::new(),
    get_blob: Timed::new(),
};

/// Blobs the driver refused, by result code.
static REFUSED: Mutex<Vec<(i32, u64)>> = Mutex::new(Vec::new());

pub(super) fn note_refused(code: windows::core::HRESULT) -> bool {
    let mut refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    let first = refused.is_empty();
    match refused.iter_mut().find(|(c, _)| *c == code.0) {
        Some((_, n)) => *n += 1,
        None => refused.push((code.0, 1)),
    }
    first
}

/// The bytes written since the start.
pub(super) fn written_bytes() -> u64 {
    STATS.written_bytes.load(Ordering::Relaxed)
}

/// The summary line's text: what the store did since the start.
pub(super) fn summary() -> String {
    let refused = {
        let refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
        let n: u64 = refused.iter().map(|(_, n)| n).sum();
        let codes: Vec<String> = refused.iter().map(|(code, n)| format!("{n} with {:#010x}", *code as u32)).collect();
        if codes.is_empty() { "0".to_owned() } else { format!("{n} ({})", codes.join(", ")) }
    };
    let n = |a: &AtomicU64| a.load(Ordering::Relaxed);
    format!(
        "made from their blob {}; made without {} (no blob {}, damaged {}, refused by the driver {refused}); \
         no blob from the driver {}; passed over (kept) {}; written {} ({:.1} MB; {} there already, {} failed), \
         waiting {} (at most {}; not kept, the writer behind: {}); reads {}; writes {}; GetCachedBlob {}; \
         made_here_without_blob={}",
        STATS.with_blob.text(),
        STATS.without.text(),
        n(&STATS.absent),
        n(&STATS.damaged),
        n(&STATS.no_blob),
        n(&STATS.passed_over),
        n(&STATS.written),
        n(&STATS.written_bytes) as f64 / 1e6,
        n(&STATS.there),
        n(&STATS.write_failed),
        n(&STATS.queued),
        n(&STATS.queued_most),
        n(&STATS.not_kept),
        STATS.read.text(),
        STATS.write.text(),
        STATS.get_blob.text(),
        MADE_HERE_WITHOUT.load(Ordering::Relaxed),
    )
}

/// How [`make`] got its pipeline.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Came {
    /// Made from its blob.
    FromBlob,
    /// Made without one (`why` not); `kept`: its blob is in the store now;
    /// `took`: the making without the blob alone (not the read, nor a
    /// making the driver refused the blob for, nor `GetCachedBlob`).
    Made { why: &'static str, kept: bool, took: Duration },
}

/// Leonida: why [`make`] made a pipeline without a usable blob ([`MadeWithout`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Without {
    /// No blob under its name.
    Absent,
    /// A file that is not whole, or could not be read.
    Damaged,
    /// A blob the driver refused, with its result code.
    Refused(i32),
}

impl Without {
    /// As the title thread's line says it (`super::make::make_here`): the driver's code in hex.
    pub(super) fn text(self) -> String {
        match self {
            Without::Absent => "no blob".to_owned(),
            Without::Damaged => "blob damaged".to_owned(),
            Without::Refused(code) => format!("blob refused by the driver ({:#010x})", code as u32),
        }
    }
}

/// The bytes of a name [`MadeWithout`] keeps, at most: a name is 32 hex digits ([`super::library::name`]).
const NAME_MOST: usize = 64;

/// Leonida: a pipeline [`make`] made without a usable blob: its name (its first [`NAME_MOST`] bytes), why, the
/// making without the blob ([`Came::Made`]'s `took`) and whether its blob is kept now. Plain data, for
/// [`take_made_without`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MadeWithout {
    name: [u8; NAME_MOST],
    len: usize,
    pub(super) without: Without,
    pub(super) took: Duration,
    pub(super) kept: bool,
}

impl MadeWithout {
    pub(super) fn new(name: &str, without: Without, took: Duration, kept: bool) -> MadeWithout {
        let mut len = name.len().min(NAME_MOST);
        while !name.is_char_boundary(len) {
            len -= 1;
        }
        let mut bytes = [0; NAME_MOST];
        bytes[..len].copy_from_slice(&name.as_bytes()[..len]);
        MadeWithout {
            name: bytes,
            len,
            without,
            took,
            kept,
        }
    }

    /// Its name as the store knows it (cut to [`NAME_MOST`] bytes).
    pub(super) fn name(&self) -> &str {
        std::str::from_utf8(&self.name[..self.len]).unwrap_or_default()
    }
}

std::thread_local! {
    /// Leonida: the last pipeline [`make`] made on this thread without a usable blob, for the line a title thread
    /// says of one it made itself (`super::make::make_here`; the workers' are never said). Plain data, no
    /// destructor (a `thread_local` with one breaks the title's own thread-exit callback).
    static MADE_WITHOUT: std::cell::Cell<Option<MadeWithout>> = const { std::cell::Cell::new(None) };
}

/// Leonida: [`MADE_WITHOUT`], which goes back to none.
pub(super) fn take_made_without() -> Option<MadeWithout> {
    MADE_WITHOUT.with(std::cell::Cell::take)
}

/// Leonida: runs `f`, and the last pipeline [`make`] made without a usable blob on this thread
/// during it (one recorded before it is let go first: never told for `f`).
pub(super) fn made_without_during<T>(f: impl FnOnce() -> T) -> (T, Option<MadeWithout>) {
    let _ = take_made_without();
    let made = f();
    (made, take_made_without())
}

/// Leonida: three hashes of what a pipeline's making handed the driver, kept with its blob
/// ([`index_line`]) and compared when the driver refuses the blob ([`refusal_line`]):
/// - `raw`: the description's parts as they lay in memory, padding and NaN payloads as they were
///   (the blend and depth-stencil states are copied whole from the title's stream);
/// - `canon`: the same parts' values, without padding and with every NaN alike;
/// - `samplers`: its static samplers' count and places as its name takes them, and whether this
///   run's `prime` made the fixed list first ([`samplers_print`]); 0 without static samplers.
///   Under one name the count and places are the same: it can differ by that list only.
///
/// Pointers are in neither: what they point at (shader code, the root signature's bytes, input
/// names) is hashed by content in their place, and the cached blob is left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Prints {
    pub(crate) raw: u64,
    pub(crate) canon: u64,
    pub(crate) samplers: u64,
}

/// Leonida: builds [`Prints`] from the parts of a description, one pass over each part.
pub(crate) struct Printer {
    raw: blake3::Hasher,
    canon: blake3::Hasher,
}

impl Printer {
    pub(crate) fn new() -> Printer {
        Printer {
            raw: blake3::Hasher::new(),
            canon: blake3::Hasher::new(),
        }
    }

    /// A part with no pointer in it, where it lies in what is handed to the driver: its bytes,
    /// padding included, for `raw`; its fields' values for `canon` (`Debug`: no padding, and every
    /// NaN printed alike).
    pub(crate) fn plain<T: std::fmt::Debug>(&mut self, part: &T) {
        let at = std::ptr::from_ref(part).cast::<u8>();
        let len = size_of::<T>();
        self.raw.update(&(len as u64).to_le_bytes());
        let mut chunk = [0u8; 64];
        for start in (0..len).step_by(chunk.len()) {
            let n = (len - start).min(chunk.len());
            for (i, byte) in chunk[..n].iter_mut().enumerate() {
                // SAFETY: within `part`. Read volatile, byte by byte: its padding as it lies in
                // memory, which is what the driver reads, not a value the compiler assumes.
                // This reads uninitialised padding on purpose (formally UB, and no sound way
                // exists), only to hash it.
                *byte = unsafe { at.add(start + i).read_volatile() };
            }
            self.raw.update(&chunk[..n]);
        }
        let text = format!("{part:?}");
        self.canon.update(&(text.len() as u64).to_le_bytes());
        self.canon.update(text.as_bytes());
    }

    /// Bytes a description points at (shader code, a root signature, an input's name): hashed
    /// once by content, the same into both.
    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        let hash = blake3::hash(bytes);
        for h in [&mut self.raw, &mut self.canon] {
            h.update(&(bytes.len() as u64).to_le_bytes());
            h.update(hash.as_bytes());
        }
    }

    pub(crate) fn finish(self, samplers: u64) -> Prints {
        Prints {
            raw: first_word(&self.raw),
            canon: first_word(&self.canon),
            samplers,
        }
    }
}

/// The first 8 bytes of a hash, little-endian.
fn first_word(h: &blake3::Hasher) -> u64 {
    u64::from_le_bytes(h.finalize().as_bytes()[..8].try_into().unwrap_or_default())
}

/// Leonida: the samplers print of a pipeline with `count` static samplers, `places` as its name
/// takes them (`super::samplers::places`) and `primed` samplers made first in the fixed order this
/// run (`super::samplers::primed`); 0 without static samplers. The place the driver gave each
/// is not seen by D3D12's callers, so not here either.
pub(crate) fn samplers_print(count: usize, places: &[u8], primed: usize) -> u64 {
    if count == 0 {
        return 0;
    }
    let mut h = blake3::Hasher::new();
    h.update(&(count as u64).to_le_bytes());
    h.update(&(primed as u64).to_le_bytes());
    h.update(places);
    first_word(&h).max(1)
}

std::thread_local! {
    /// Leonida: the prints of what the last making on this thread handed the driver
    /// ([`note_handed`]), taken by [`make`] after each try. Plain data, no destructor (a
    /// `thread_local` with one breaks the title's own thread-exit callback).
    static HANDED: std::cell::Cell<Option<Prints>> = const { std::cell::Cell::new(None) };
}

/// Leonida: notes the prints of what a making on this thread just handed the driver: by the
/// host pipeline's creation, after a making without a blob (its blob is to be kept) or a refused
/// one.
pub(crate) fn note_handed(prints: Prints) {
    HANDED.with(|h| h.set(Some(prints)));
}

/// Leonida: [`HANDED`], which goes back to none.
fn take_handed() -> Option<Prints> {
    HANDED.with(std::cell::Cell::take)
}

/// Leonida: the version of the prints ([`Printer`] and the parts its callers give it), written
/// before them ([`index_line`]): a line of another version is not compared
/// ([`written_prints_in`]). Bump it whenever what is hashed changes.
const PRINTS_VERSION: u32 = 1;

/// Leonida: the line in [`INDEX`] of the blob `name` of `shape` written by the process `pid`: the
/// three words earlier builds wrote, then its prints' version and its prints if its making
/// noted them.
fn index_line(name: &str, shape: &[u8; 16], pid: u32, prints: Option<Prints>) -> String {
    use std::fmt::Write;
    let mut line = format!("{name} {} {pid}", hex(shape));
    if let Some(p) = prints {
        let _ = write!(
            line,
            " pv={PRINTS_VERSION} raw={:016x} canon={:016x} samplers={:016x}",
            p.raw, p.canon, p.samplers
        );
    }
    line.push('\n');
    line
}

/// Leonida: the prints of each name's last line in the index `text`; `None` for a line without
/// them (an older build's) or of another version of them ([`PRINTS_VERSION`]).
fn written_prints_in(text: &str) -> HashMap<String, Option<Prints>> {
    let mut written = HashMap::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let (Some(name), Some(_), Some(_)) = (words.next(), words.next(), words.next()) else {
            continue;
        };
        let (mut version, mut raw, mut canon, mut samplers) = (None, None, None, None);
        for (key, value) in words.filter_map(|word| word.split_once('=')) {
            let hex = u64::from_str_radix(value, 16).ok();
            match key {
                "pv" => version = value.parse::<u32>().ok(),
                "raw" => raw = hex,
                "canon" => canon = hex,
                "samplers" => samplers = hex,
                _ => {}
            }
        }
        let prints = match (version, raw, canon, samplers) {
            (Some(PRINTS_VERSION), Some(raw), Some(canon), Some(samplers)) => Some(Prints {
                raw,
                canon,
                samplers,
            }),
            _ => None,
        };
        written.insert(name.to_owned(), prints);
    }
    written
}

/// Leonida: what the line of a refusal says ([`refusal_line`]).
#[derive(Debug, PartialEq)]
pub(super) struct RefusalLine {
    pub(super) code: String,
    pub(super) raw: String,
    pub(super) canon: String,
    pub(super) samplers: String,
    pub(super) verdict: &'static str,
}

/// Leonida: the line of a refusal with `code`: each of the prints the refused making handed the
/// driver (`now`) against those of the blob's writing (`then`; unknown when none were recorded),
/// and what differs first: the fixed sampler list, the values, or the raw bytes alone (a
/// difference seen, not proof that the driver reads them); all the same leaves the driver's
/// side.
fn refusal_line(code: i32, now: Option<Prints>, then: Option<Prints>) -> RefusalLine {
    let word = |v: u64, samplers: bool| {
        if samplers && v == 0 {
            "none".to_owned()
        } else {
            format!("{v:016x}")
        }
    };
    let versus = |now: Option<u64>, then: Option<u64>, samplers: bool| match (now, then) {
        (Some(a), Some(b)) if a == b => format!("same {}", word(a, samplers)),
        (Some(a), Some(b)) => format!(
            "differs: now {}, at write {}",
            word(a, samplers),
            word(b, samplers)
        ),
        (a, b) => {
            let known =
                |v: Option<u64>| v.map_or_else(|| "unknown".to_owned(), |v| word(v, samplers));
            format!("now {}, at write {}", known(a), known(b))
        }
    };
    let verdict = match (now, then) {
        (None, _) => "not measured now",
        (_, None) => {
            "no prints recorded at write (older build, unreadable index or not yet written)"
        }
        (Some(n), Some(t)) if n.samplers != t.samplers => {
            "fixed sampler list made first in one run only"
        }
        (Some(n), Some(t)) if n.canon != t.canon => "description values differ under one name",
        (Some(n), Some(t)) if n.raw != t.raw => {
            "raw bytes differ, values the same (padding or NaN payload): \
             a difference seen, not proof the driver reads them"
        }
        (Some(n), _) if n.samplers == 0 => "same description, no static samplers: driver side",
        _ => "same description and sampler list: driver side, or the places the driver gave",
    };
    RefusalLine {
        code: format!("{:#010x}", code as u32),
        raw: versus(now.map(|p| p.raw), then.map(|p| p.raw), false),
        canon: versus(now.map(|p| p.canon), then.map(|p| p.canon), false),
        samplers: versus(now.map(|p| p.samplers), then.map(|p| p.samplers), true),
        verdict,
    }
}

/// Leonida: the line of the refusal with `code` of the blob `name` in `store`: the prints the
/// refused making handed the driver ([`note_handed`]) against those of the blob's writing
/// ([`Store::written_prints`]).
fn refusal_of(store: &Store, name: &str, code: i32) -> RefusalLine {
    refusal_line(code, take_handed(), store.written_prints(name))
}

/// Leonida: the refusals said by name in a run, at most ([`say_refusal`]).
const REFUSALS_LISTED: u32 = 100;
/// Leonida: the refusals met since the start, said or not ([`say_refusal`]).
static REFUSALS_SAID: AtomicU32 = AtomicU32::new(0);

/// Leonida: says the refusal with `code` of the blob `name` ([`refusal_of`]), the first
/// [`REFUSALS_LISTED`] of the run; then one line that further ones are not listed (the summary
/// line counts them all, by code).
fn say_refusal(store: &Store, name: &str, code: i32) {
    let n = REFUSALS_SAID
        .fetch_add(1, Ordering::Relaxed)
        .saturating_add(1);
    match say(n, REFUSALS_LISTED) {
        Say::Line => {
            let line = refusal_of(store, name, code);
            tracing::warn!(
                name,
                code = %line.code,
                raw = %line.raw,
                canon = %line.canon,
                samplers = %line.samplers,
                verdict = line.verdict,
                "pipeline blobs: the driver refused a blob: what its making handed the driver now and at the blob's writing"
            );
        }
        Say::NotListed => tracing::warn!(
            listed = REFUSALS_LISTED,
            "pipeline blobs: further refusals are not listed (the summary line counts them by code)"
        ),
        Say::Nothing => {}
    }
}

/// Leonida: how a capped line says its `n`th case (from 1, [`say`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Say {
    /// Its own line.
    Line,
    /// The line that says further ones are not listed.
    NotListed,
    /// Nothing: counted only.
    Nothing,
}

/// Leonida: how a line capped at `listed` says its `n`th case (from 1): a line each up to
/// `listed`, one notice after them, then nothing.
pub(super) fn say(n: u32, listed: u32) -> Say {
    if n <= listed {
        Say::Line
    } else if n == listed.saturating_add(1) {
        Say::NotListed
    } else {
        Say::Nothing
    }
}

/// Leonida: the pipelines title threads made themselves without a usable blob since the start
/// (`super::make::make_here`): all of them, listed by name or not, in the [`summary`] line.
static MADE_HERE_WITHOUT: AtomicU32 = AtomicU32::new(0);

/// Leonida: counts a pipeline a title thread made itself without a usable blob
/// ([`MADE_HERE_WITHOUT`]); the count with it.
pub(super) fn note_made_here_without() -> u32 {
    MADE_HERE_WITHOUT
        .fetch_add(1, Ordering::Relaxed)
        .saturating_add(1)
}

/// The pipeline named `name`: made by `create` from its blob if `store` has
/// one, else (or if the driver refuses the blob) by `create(None)`, its blob
/// (`blob_of`) then kept (`shape` for [`INDEX`]). Generic over the pipeline
/// for the tests.
pub(super) fn make<T>(
    store: &Store,
    name: &str,
    shape: Option<[u8; 16]>,
    create: impl Fn(Option<&[u8]>) -> windows::core::Result<T>,
    blob_of: impl FnOnce(&T) -> windows::core::Result<Vec<u8>>,
) -> windows::core::Result<(T, Came)> {
    let (why, replace, without) = match store.read(name) {
        Found::Blob(blob) => {
            let _ = take_handed();
            let began = Instant::now();
            match create(Some(&blob)) {
                Ok(made) => {
                    STATS.with_blob.add(began.elapsed());
                    return Ok((made, Came::FromBlob));
                }
                Err(e) => {
                    if note_refused(e.code()) {
                        tracing::info!(error = %e, "pipeline blobs: the driver refused a blob (another driver or card, or another description): its pipeline is made without it and the blob replaced; the summary line counts them by code");
                    }
                    say_refusal(store, name, e.code().0);
                    ("its blob was refused", true, Without::Refused(e.code().0))
                }
            }
        }
        Found::Absent => {
            STATS.absent.fetch_add(1, Ordering::Relaxed);
            ("no blob", false, Without::Absent)
        }
        Found::Damaged => {
            STATS.damaged.fetch_add(1, Ordering::Relaxed);
            ("its blob was damaged", true, Without::Damaged)
        }
    };
    let _ = take_handed();
    let began = Instant::now();
    let made = create(None)?;
    let took = began.elapsed();
    STATS.without.add(took);
    // Leonida: what this making handed the driver, kept with its blob.
    let handed = take_handed();
    let asked = Instant::now();
    let blob = blob_of(&made);
    STATS.get_blob.add(asked.elapsed());
    let kept = match blob {
        Ok(blob) if !blob.is_empty() => store.keep(name, Arc::from(blob), replace, shape, handed),
        Ok(_) => {
            STATS.no_blob.fetch_add(1, Ordering::Relaxed);
            false
        }
        Err(e) => {
            if STATS.no_blob.fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!(error = %e, "pipeline blobs: the driver gave no blob for a pipeline: the next run makes it again");
            }
            false
        }
    };
    MADE_WITHOUT.with(|m| m.set(Some(MadeWithout::new(name, without, took, kept))));
    Ok((made, Came::Made { why, kept, took }))
}

/// The driver's blob of `pso`, copied out.
pub(super) fn blob_of(pso: &windows::Win32::Graphics::Direct3D12::ID3D12PipelineState) -> windows::core::Result<Vec<u8>> {
    // SAFETY: a live pipeline; the blob's bytes are copied before it is let go.
    unsafe {
        let blob = pso.GetCachedBlob()?;
        let (at, len) = (blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
        Ok(if at.is_null() || len == 0 { Vec::new() } else { std::slice::from_raw_parts(at, len).to_vec() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use windows::Win32::Foundation::E_INVALIDARG;

    const NAME: &str = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";

    #[test]
    fn a_file_reads_back_as_its_blob() {
        let blob = b"a blob of the driver's".repeat(40);
        let bytes = file_bytes(&blob);
        assert_eq!(bytes.len(), HEAD + blob.len());
        assert_eq!(&bytes[..8], &TAG);
        assert_eq!(blob_in(&bytes), Some(&blob[..]));
    }

    #[test]
    fn a_damaged_file_is_no_blob() {
        let blob = b"a blob of the driver's".repeat(40);
        let good = file_bytes(&blob);
        // Cut short, in the head and in the blob.
        assert_eq!(blob_in(&good[..HEAD - 1]), None);
        assert_eq!(blob_in(&good[..good.len() - 1]), None);
        // Another tag.
        let mut tag = good.clone();
        tag[0] ^= 1;
        assert_eq!(blob_in(&tag), None);
        // A byte of the blob changed.
        let mut changed = good.clone();
        changed[HEAD + 5] ^= 0x40;
        assert_eq!(blob_in(&changed), None);
        // A longer length than the blob.
        let mut long = good.clone();
        long[8] = long[8].wrapping_add(1);
        assert_eq!(blob_in(&long), None);
        // A head and no blob.
        assert_eq!(blob_in(&file_bytes(&[])), None);
        // On disk: damaged, and a missing file is absent.
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        assert!(matches!(store.read(NAME), Found::Absent));
        let path = file_of(dir.path(), NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &changed).unwrap();
        assert!(matches!(store.read(NAME), Found::Damaged));
        std::fs::write(&path, &good).unwrap();
        assert!(matches!(store.read(NAME), Found::Blob(b) if *b == blob[..]));
    }

    #[test]
    fn an_earlier_drivers_folder_of_this_card_is_removed_and_others_stay() {
        let cache = tempfile::tempdir().unwrap();
        let current = cache.path().join("blobs-10de-2820-002000000010085c-2167387de750");
        let old = cache.path().join("blobs-10de-2820-002000000010080a-0123456789ab");
        // A second card of the same model and driver (another make): its own live folder.
        let twin = cache.path().join("blobs-10de-2820-002000000010085c-cccccccccccc");
        let other_card = cache.path().join("blobs-10de-2786-002000000010080a-aaaaaaaaaaaa");
        let other_vendor = cache.path().join("blobs-1002-2820-002000000010080a-bbbbbbbbbbbb");
        let hand_copy = cache.path().join("blobs-10de-2820-002000000010080a-0123456789ab - Copy");
        for dir in [&current, &old, &twin, &other_card, &other_vendor, &hand_copy] {
            std::fs::create_dir_all(dir.join("0f")).unwrap();
            std::fs::write(dir.join("0f").join("x.pso"), vec![1u8; 4_096]).unwrap();
        }
        assert_eq!(super::remove_stale_folders(&current), 4_096);
        assert!(!old.exists());
        for kept in [&current, &twin, &other_card, &other_vendor, &hand_copy] {
            assert!(kept.join("0f").join("x.pso").exists(), "{} must stay", kept.display());
        }
        assert_eq!(super::remove_stale_folders(&current), 0);
        assert_eq!(super::folder_parts("names.txt"), None);
        assert_eq!(super::folder_parts("blobs-10de-2820-not-hex"), None);
    }

    #[test]
    fn folders_differ_by_card_and_driver() {
        let a = BlobScope {
            description: "NVIDIA GeForce RTX 4070".into(),
            vendor: 0x10de,
            device: 0x2786,
            subsystem: 0x1234,
            revision: 0xa1,
            driver: 0x0020_0010_0016_3b52,
        };
        assert_eq!(a.folder(), a.clone().folder());
        assert!(a.folder().starts_with("blobs-10de-2786-0020001000163b52-"));
        assert_ne!(a.folder(), BlobScope { driver: a.driver + 1, ..a.clone() }.folder());
        assert_ne!(a.folder(), BlobScope { subsystem: 1, ..a.clone() }.folder());
        assert_ne!(a.folder(), BlobScope { description: "another".into(), ..a.clone() }.folder());
        assert_eq!(file_of(Path::new("x"), NAME), Path::new("x").join("0f").join(format!("{NAME}.pso")));
    }

    /// Waits until the file of `name` under `dir` holds `blob`.
    fn written(dir: &Path, name: &str, blob: &[u8]) {
        let began = Instant::now();
        while std::fs::read(file_of(dir, name)).ok().as_deref() != Some(&file_bytes(blob)[..]) {
            assert!(began.elapsed() < Duration::from_secs(10), "the blob of {name} was not written");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_writer_renames_a_whole_file_and_keeps_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        assert!(store.keep(NAME, Arc::from(&b"first"[..]), false, None, None));
        written(dir.path(), NAME, b"first");
        assert!(store.has(NAME));
        // No temporary file is left beside it.
        let beside: Vec<_> = std::fs::read_dir(file_of(dir.path(), NAME).parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(beside, [std::ffi::OsStr::new(&format!("{NAME}.pso"))]);
        // Not written over unless asked.
        let began = Instant::now();
        while store.waiting().contains_key(NAME) {
            assert!(began.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        store.keep(NAME, Arc::from(&b"second"[..]), false, None, None);
        assert!(flush(Duration::from_secs(10)));
        assert_eq!(std::fs::read(file_of(dir.path(), NAME)).unwrap(), file_bytes(b"first"));
        store.keep(NAME, Arc::from(&b"third"[..]), true, None, None);
        written(dir.path(), NAME, b"third");
    }

    #[test]
    fn a_blob_waiting_for_the_writer_is_found() {
        // No folder: the blob only ever waits.
        let store = Store::new(None);
        assert!(!store.has(NAME));
        store.keep(NAME, Arc::from(&b"kept"[..]), false, None, None);
        assert!(store.has(NAME));
        assert!(matches!(store.read(NAME), Found::Blob(b) if &*b == b"kept"));
    }

    /// A driver for [`make`]: accepts the blob `own` only, and gives it.
    struct Driver(RefCell<Vec<&'static str>>);

    impl Driver {
        fn make(&self, store: &Store, own: &'static [u8]) -> Came {
            let (made, came) = make(
                store,
                NAME,
                None,
                |blob| {
                    self.0.borrow_mut().push(match blob {
                        Some(b) if b == own => "from blob",
                        Some(_) => return Err(E_INVALIDARG.into()),
                        None => "compiled",
                    });
                    Ok(own)
                },
                |made| Ok(made.to_vec()),
            )
            .unwrap();
            assert_eq!(made, own);
            // The time of the making is not compared.
            match came {
                Came::Made { why, kept, .. } => Came::Made { why, kept, took: Duration::ZERO },
                came => came,
            }
        }

        fn calls(&self) -> Vec<&'static str> {
            self.0.take()
        }
    }

    #[test]
    fn a_pipeline_is_made_once_then_from_its_blob_and_a_refused_one_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let driver = Driver(RefCell::new(Vec::new()));
        let store = Store::new(Some(dir.path().to_owned()));
        assert_eq!(driver.make(&store, b"driver A"), Came::Made { why: "no blob", kept: true, took: Duration::ZERO });
        // Found while it waits, or on disk.
        assert_eq!(driver.make(&store, b"driver A"), Came::FromBlob);
        assert_eq!(driver.calls(), ["compiled", "from blob"]);
        written(dir.path(), NAME, b"driver A");
        // The next run, from the file.
        let store = Store::new(Some(dir.path().to_owned()));
        assert_eq!(driver.make(&store, b"driver A"), Came::FromBlob);
        assert_eq!(driver.calls(), ["from blob"]);
        // Another driver refuses it: made, and the file replaced.
        let store = Store::new(Some(dir.path().to_owned()));
        assert_eq!(driver.make(&store, b"driver B"), Came::Made { why: "its blob was refused", kept: true, took: Duration::ZERO });
        assert_eq!(driver.calls(), ["compiled"]);
        written(dir.path(), NAME, b"driver B");
        // A damaged file: made, and written again.
        let path = file_of(dir.path(), NAME);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[HEAD] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        assert_eq!(driver.make(&store, b"driver B"), Came::Made { why: "its blob was damaged", kept: true, took: Duration::ZERO });
        written(dir.path(), NAME, b"driver B");
        let store = Store::new(Some(dir.path().to_owned()));
        assert_eq!(driver.make(&store, b"driver B"), Came::FromBlob);
    }

    /// Leonida: a pipeline made without a usable blob is told once on its thread, for the line a title thread
    /// says of one it made itself (`super::super::make::make_here`): its name, why (the driver's code when it
    /// refused the blob), the making without the blob, and whether its blob is kept now. One made from its blob
    /// tells nothing.
    #[test]
    fn a_making_without_a_usable_blob_is_told_once_with_its_name_reason_and_code() {
        let _ = take_made_without();
        let told = || take_made_without().map(|m| (m.name().to_owned(), m.without, m.kept));
        let dir = tempfile::tempdir().unwrap();
        let driver = Driver(RefCell::new(Vec::new()));
        let store = Store::new(Some(dir.path().to_owned()));
        driver.make(&store, b"driver A");
        assert_eq!(told(), Some((NAME.to_owned(), Without::Absent, true)));
        // Taken: told once.
        assert_eq!(told(), None);
        // Made from its blob: nothing told.
        assert_eq!(driver.make(&store, b"driver A"), Came::FromBlob);
        assert_eq!(told(), None);
        written(dir.path(), NAME, b"driver A");
        // Another driver refuses it: told with the driver's code.
        let store = Store::new(Some(dir.path().to_owned()));
        driver.make(&store, b"driver B");
        assert_eq!(
            told(),
            Some((NAME.to_owned(), Without::Refused(E_INVALIDARG.0), true))
        );
        written(dir.path(), NAME, b"driver B");
        // A damaged file.
        let path = file_of(dir.path(), NAME);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[HEAD] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        driver.make(&store, b"driver B");
        assert_eq!(told(), Some((NAME.to_owned(), Without::Damaged, true)));
        // The driver gives no blob: told as not kept, with the making's own time.
        let store = Store::new(None);
        let (_, came) = make(
            &store,
            NAME,
            None,
            |_| {
                std::thread::sleep(Duration::from_millis(2));
                Ok(())
            },
            |_| Ok(Vec::new()),
        )
        .unwrap();
        let Came::Made { took, .. } = came else {
            panic!("made without a blob: {came:?}")
        };
        let made = take_made_without().expect("told");
        assert_eq!(
            (made.name(), made.without, made.kept, made.took),
            (NAME, Without::Absent, false, took)
        );
        assert!(made.took >= Duration::from_millis(2), "{:?}", made.took);
    }

    /// Leonida: what a title thread's making tells is only a pipeline made without a usable blob
    /// during it ([`made_without_during`]): a record left on the thread before it never comes out.
    #[test]
    fn only_a_making_during_the_call_is_told_and_a_stale_record_never() {
        let _ = take_made_without();
        let store = Store::new(None);
        let absent = |store: &Store, name: &str| {
            make(store, name, None, |_| Ok(7), |_| Ok(Vec::new()))
                .unwrap()
                .0
        };
        // Made before the call and not taken: stale.
        absent(&store, NAME);
        let ((), told) = made_without_during(|| ());
        assert_eq!(told, None);
        // Made during the call: told, and taken.
        let other = "1f1e2d3c4b5a69788796a5b4c3d2e1f0";
        let (made, told) = made_without_during(|| absent(&store, other));
        assert_eq!(made, 7);
        assert_eq!(told.map(|m| m.name().to_owned()), Some(other.to_owned()));
        assert_eq!(take_made_without(), None);
    }

    /// Leonida: the summary line counts every pipeline a title thread made itself without a usable
    /// blob ([`note_made_here_without`]), also those past the listed ones.
    #[test]
    fn the_summary_counts_the_title_threads_makings_without_a_blob() {
        let n = note_made_here_without();
        assert!(n >= 1);
        let text = summary();
        assert!(
            text.contains(&format!("made_here_without_blob={n}")),
            "{text}"
        );
    }

    /// Leonida: a name longer than [`MadeWithout`] keeps is cut on a character's boundary.
    #[test]
    fn a_long_name_is_cut_where_a_character_ends() {
        let long = format!("a{}", "é".repeat(NAME_MOST));
        let made = MadeWithout::new(&long, Without::Absent, Duration::ZERO, false);
        assert!(
            made.name().len() <= NAME_MOST && made.name().len() >= NAME_MOST - 1,
            "{}",
            made.name().len()
        );
        assert!(long.starts_with(made.name()));
        assert_eq!(
            MadeWithout::new(NAME, Without::Absent, Duration::ZERO, false).name(),
            NAME
        );
    }

    /// Leonida: why a pipeline had no usable blob, as the title thread's line says it: the driver's code in hex.
    #[test]
    fn a_reason_reads_with_the_drivers_code_in_hex() {
        assert_eq!(Without::Absent.text(), "no blob");
        assert_eq!(Without::Damaged.text(), "blob damaged");
        assert_eq!(
            Without::Refused(E_INVALIDARG.0).text(),
            "blob refused by the driver (0x80070057)"
        );
        assert_eq!(
            Without::Refused(0x887e_0003_u32 as i32).text(),
            "blob refused by the driver (0x887e0003)"
        );
    }

    #[test]
    fn misses_kept_by_an_earlier_run_under_another_name_are_counted() {
        let shape = |n: u8| [n; 16];
        let text = format!(
            "aaaa {} 100\nbbbb {} 100\ncccc {} 200\nnot a line\n",
            hex(&shape(1)),
            hex(&shape(2)),
            hex(&shape(3))
        );
        let misses = [
            // Kept before under another name.
            (shape(1), "zzzz".to_owned()),
            // Kept before under its own name (written again, not moved).
            (shape(2), "bbbb".to_owned()),
            // Written by this process (200): not earlier.
            (shape(3), "yyyy".to_owned()),
            // Never kept.
            (shape(4), "xxxx".to_owned()),
        ];
        let (n, first) = elsewhere(&text, "200", &misses);
        assert_eq!(n, 1);
        assert_eq!(first, Some(("zzzz".to_owned(), "aaaa".to_owned())));
    }

    #[test]
    fn the_writer_lists_what_it_wrote_and_temporaries_of_others_go() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        assert!(store.keep(NAME, Arc::from(&b"listed"[..]), false, Some([7; 16]), None));
        written(dir.path(), NAME, b"listed");
        assert!(flush(Duration::from_secs(10)));
        let began = Instant::now();
        let line = format!("{NAME} {} {}", hex(&[7; 16]), std::process::id());
        while !std::fs::read_to_string(dir.path().join(INDEX)).unwrap_or_default().contains(&line) {
            assert!(began.elapsed() < Duration::from_secs(10), "no line in the index");
            std::thread::sleep(Duration::from_millis(5));
        }
        // This process's line is not an earlier run's.
        let misses = [([7; 16], "another".to_owned())];
        assert_eq!(store.kept_elsewhere(&misses).map(|(n, _)| n), Some(0));
        let fan = file_of(dir.path(), NAME).parent().unwrap().to_owned();
        let theirs = fan.join(format!("{NAME}.pso.tmp-1"));
        let mine = fan.join(format!("{NAME}.pso.tmp-{}", std::process::id()));
        std::fs::write(&theirs, b"cut").unwrap();
        std::fs::write(&mine, b"mine").unwrap();
        remove_temporaries(dir.path());
        assert!(!theirs.exists());
        assert!(mine.exists());
        assert!(file_of(dir.path(), NAME).is_file());
    }

    /// The prints of one part alone.
    fn print_of<T: std::fmt::Debug>(part: &T) -> Prints {
        let mut p = Printer::new();
        p.plain(part);
        p.finish(0)
    }

    /// Leonida: the padding bytes of a part copied whole from the title (a blend target's three
    /// after its write mask, the depth-stencil state's two after its stencil masks) change the
    /// raw print and leave the canonical one; a value changes both.
    #[test]
    fn padding_changes_the_raw_print_and_not_the_canonical_one() {
        use std::mem::offset_of;
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_BLEND_DESC, D3D12_DEPTH_STENCIL_DESC, D3D12_RENDER_TARGET_BLEND_DESC,
        };
        let mask = offset_of!(D3D12_RENDER_TARGET_BLEND_DESC, RenderTargetWriteMask);
        assert_eq!(size_of::<D3D12_RENDER_TARGET_BLEND_DESC>(), mask + 4);
        // SAFETY: plain data, every byte zero (padding included).
        let a: D3D12_BLEND_DESC = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let mut b: D3D12_BLEND_DESC = unsafe { std::mem::zeroed() };
        let pad = offset_of!(D3D12_BLEND_DESC, RenderTarget) + mask + 1;
        // SAFETY: a padding byte inside `b`.
        unsafe { std::ptr::from_mut(&mut b).cast::<u8>().add(pad).write(0xa5) };
        let (pa, pb) = (print_of(&a), print_of(&b));
        assert_ne!(pa.raw, pb.raw);
        assert_eq!(pa.canon, pb.canon);
        // SAFETY: as above.
        let mut c: D3D12_BLEND_DESC = unsafe { std::mem::zeroed() };
        c.RenderTarget[3].BlendEnable = true.into();
        let pc = print_of(&c);
        assert_ne!(pa.raw, pc.raw);
        assert_ne!(pa.canon, pc.canon);

        let masks = offset_of!(D3D12_DEPTH_STENCIL_DESC, StencilWriteMask);
        assert_eq!(offset_of!(D3D12_DEPTH_STENCIL_DESC, FrontFace), masks + 3);
        // SAFETY: as above.
        let a: D3D12_DEPTH_STENCIL_DESC = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        let mut b: D3D12_DEPTH_STENCIL_DESC = unsafe { std::mem::zeroed() };
        // SAFETY: a padding byte inside `b`.
        unsafe {
            std::ptr::from_mut(&mut b)
                .cast::<u8>()
                .add(masks + 2)
                .write(0x5a)
        };
        let (pa, pb) = (print_of(&a), print_of(&b));
        assert_ne!(pa.raw, pb.raw);
        assert_eq!(pa.canon, pb.canon);
    }

    /// Leonida: a NaN's payload or sign in the rasterizer's floats changes the raw print and
    /// leaves the canonical one; a number in their place changes both.
    #[test]
    fn a_nan_payload_changes_the_raw_print_and_not_the_canonical_one() {
        use windows::Win32::Graphics::Direct3D12::D3D12_RASTERIZER_DESC;
        let clamp = |bits: u32| D3D12_RASTERIZER_DESC {
            DepthBiasClamp: f32::from_bits(bits),
            ..Default::default()
        };
        let quiet = print_of(&clamp(0x7fc0_0000));
        let payload = print_of(&clamp(0x7fc0_0001));
        let negative = print_of(&clamp(0xffc0_0000));
        assert_ne!(quiet.raw, payload.raw);
        assert_ne!(quiet.raw, negative.raw);
        assert_eq!(quiet.canon, payload.canon);
        assert_eq!(quiet.canon, negative.canon);
        let one = print_of(&clamp(0x3f80_0000));
        assert_ne!(one.raw, quiet.raw);
        assert_ne!(one.canon, quiet.canon);
    }

    /// Leonida: bytes a description points at are hashed by content, the same in both prints;
    /// the samplers print is 0 without static samplers and follows the places and the fixed list.
    #[test]
    fn pointed_bytes_count_by_content_and_samplers_by_places() {
        let print = |bytes: &[u8]| {
            let mut p = Printer::new();
            p.bytes(bytes);
            p.finish(0)
        };
        let code = vec![1u8, 2, 3];
        assert_eq!(print(&code), print(&code.clone()));
        let other = print(&[1, 2, 4]);
        assert_ne!(print(&code).raw, other.raw);
        assert_ne!(print(&code).canon, other.canon);
        assert_eq!(samplers_print(0, b"", 25), 0);
        let some = samplers_print(2, b"places 1 2", 25);
        assert_ne!(some, 0);
        assert_eq!(samplers_print(2, b"places 1 2", 25), some);
        assert_ne!(samplers_print(2, b"places 2 1", 25), some);
        assert_ne!(samplers_print(2, b"places 1 2", 0), some);
    }

    /// Leonida: a written blob's prints go on its index line after the three words earlier builds
    /// wrote, with their format's version, and read back; a line without them (an older build's)
    /// or of another version reads as unknown, and the last line of a name is its blob's.
    #[test]
    fn a_blobs_prints_round_trip_through_its_index_line() {
        let p = Prints {
            raw: 0x0123_4567_89ab_cdef,
            canon: 1,
            samplers: 0,
        };
        let line = index_line(NAME, &[7; 16], 42, Some(p));
        assert_eq!(
            line,
            format!(
                "{NAME} {} 42 pv=1 raw=0123456789abcdef canon=0000000000000001 samplers=0000000000000000\n",
                hex(&[7; 16])
            )
        );
        let old = index_line("aaaa", &[1; 16], 41, None);
        assert_eq!(old, format!("aaaa {} 41\n", hex(&[1; 16])));
        let read = written_prints_in(&format!("{old}{line}not a line\n"));
        assert_eq!(read.get(NAME), Some(&Some(p)));
        assert_eq!(read.get("aaaa"), Some(&None));
        let again = index_line(NAME, &[7; 16], 43, None);
        assert_eq!(
            written_prints_in(&format!("{line}{again}")).get(NAME),
            Some(&None)
        );
        // Prints of another version of the print code, or with none, are not compared.
        for other in [
            line.replace(" pv=1 ", " pv=2 "),
            line.replace(" pv=1 ", " "),
        ] {
            assert_eq!(written_prints_in(&other).get(NAME), Some(&None), "{other}");
        }
        // Earlier builds' reader takes the first three words only.
        let (n, _) = elsewhere(&line, "99", &[([7; 16], "other".to_owned())]);
        assert_eq!(n, 1);
    }

    /// Leonida: what a refusal line says: each print now and at the writing, and which one
    /// differs first (the fixed sampler list, then values, then raw bytes alone).
    #[test]
    fn a_refusal_line_says_what_differs_since_the_writing() {
        let code = E_INVALIDARG.0;
        let then = Prints {
            raw: 0xa,
            canon: 0xb,
            samplers: 0,
        };
        assert_eq!(
            refusal_line(code, Some(Prints { raw: 0xc, ..then }), Some(then)),
            RefusalLine {
                code: "0x80070057".to_owned(),
                raw: "differs: now 000000000000000c, at write 000000000000000a".to_owned(),
                canon: "same 000000000000000b".to_owned(),
                samplers: "same none".to_owned(),
                verdict: "raw bytes differ, values the same (padding or NaN payload): \
                          a difference seen, not proof the driver reads them",
            }
        );
        let verdict =
            |now: Prints, then: Option<Prints>| refusal_line(code, Some(now), then).verdict;
        let values = Prints {
            raw: 0xc,
            canon: 0xd,
            ..then
        };
        assert_eq!(
            verdict(values, Some(then)),
            "description values differ under one name"
        );
        let placed = Prints {
            samplers: 0x5,
            ..then
        };
        let moved = Prints {
            samplers: 0x6,
            ..placed
        };
        let one_run = "fixed sampler list made first in one run only";
        assert_eq!(verdict(moved, Some(placed)), one_run);
        // The sampler list first: also when the values differ too.
        let both = Prints {
            canon: 0xd,
            ..moved
        };
        assert_eq!(verdict(both, Some(placed)), one_run);
        assert_eq!(
            verdict(then, Some(then)),
            "same description, no static samplers: driver side"
        );
        assert_eq!(
            verdict(placed, Some(placed)),
            "same description and sampler list: driver side, or the places the driver gave"
        );
        let unknown = refusal_line(code, Some(then), None);
        assert_eq!(unknown.raw, "now 000000000000000a, at write unknown");
        assert_eq!(
            unknown.verdict,
            "no prints recorded at write (older build, unreadable index or not yet written)"
        );
        assert_eq!(
            refusal_line(code, None, Some(then)).verdict,
            "not measured now"
        );
        assert_eq!(REFUSALS_LISTED, 100);
        assert_eq!(say(REFUSALS_LISTED, REFUSALS_LISTED), Say::Line);
        assert_eq!(say(REFUSALS_LISTED + 1, REFUSALS_LISTED), Say::NotListed);
        assert_eq!(say(REFUSALS_LISTED + 2, REFUSALS_LISTED), Say::Nothing);
    }

    /// Leonida: a blob kept after a making carries the prints that making handed the driver to
    /// its index line; a later run finds them, and a refusal there compares them with its own
    /// (and is said: counted).
    #[test]
    fn a_refusal_finds_the_prints_of_the_blobs_writing() {
        let _ = take_handed();
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        let at_write = Prints {
            raw: 1,
            canon: 2,
            samplers: 3,
        };
        let made = |store: &Store, now: Prints, own: &'static [u8]| {
            make(
                store,
                NAME,
                Some([7; 16]),
                |blob| {
                    note_handed(now);
                    match blob {
                        Some(b) if b != own => Err(E_INVALIDARG.into()),
                        _ => Ok(()),
                    }
                },
                |_| Ok(own.to_vec()),
            )
            .unwrap()
        };
        made(&store, at_write, b"driver A");
        let began = Instant::now();
        while !std::fs::read_to_string(dir.path().join(INDEX))
            .unwrap_or_default()
            .contains("raw=")
        {
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "no prints in the index"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let later = Store::new(Some(dir.path().to_owned()));
        assert_eq!(later.written_prints(NAME), Some(at_write));
        assert_eq!(
            later.written_prints("ffffffffffffffffffffffffffffffff"),
            None
        );
        assert_eq!(Store::new(None).written_prints(NAME), None);
        // The refusal's own prints are those its making handed the driver.
        let now = Prints { raw: 9, ..at_write };
        note_handed(now);
        assert_eq!(
            refusal_of(&later, NAME, E_INVALIDARG.0),
            refusal_line(E_INVALIDARG.0, Some(now), Some(at_write))
        );
        assert_eq!(take_handed(), None);
        // A refusal in `make` is said.
        let before = REFUSALS_SAID.load(Ordering::Relaxed);
        let (_, came) = made(&Store::new(Some(dir.path().to_owned())), now, b"driver B");
        assert!(matches!(
            came,
            Came::Made {
                why: "its blob was refused",
                ..
            }
        ));
        assert!(REFUSALS_SAID.load(Ordering::Relaxed) > before);
    }

    /// Waits until `store` tells `prints` for `name`.
    fn told(store: &Store, name: &str, prints: Option<Prints>) {
        let began = Instant::now();
        while store.written_prints(name) != prints {
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "{name}: not {prints:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Leonida: the index is read when the store opens, on a thread of its own: what a refusal
    /// finds later is what was read then, with no read of the file at the refusal.
    #[test]
    fn the_index_is_read_when_the_store_opens() {
        let dir = tempfile::tempdir().unwrap();
        let p = Prints {
            raw: 4,
            canon: 5,
            samplers: 6,
        };
        std::fs::write(
            dir.path().join(INDEX),
            index_line(NAME, &[7; 16], 1, Some(p)),
        )
        .unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        assert!(store.index_read(Duration::from_secs(10)));
        std::fs::remove_file(dir.path().join(INDEX)).unwrap();
        assert_eq!(store.written_prints(NAME), Some(p));
        // Without a folder there is nothing to read.
        assert!(Store::new(None).index_read(Duration::ZERO));
    }

    /// Leonida: what the writer writes after the index was read is told too: a blob with its
    /// prints, then one written without an index line (its prints unknown since).
    #[test]
    fn the_writer_keeps_what_the_store_tells_up_to_date() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        assert!(store.index_read(Duration::from_secs(10)));
        assert_eq!(store.written_prints(NAME), None);
        let p = Prints {
            raw: 7,
            canon: 8,
            samplers: 9,
        };
        assert!(store.keep(
            NAME,
            Arc::from(&b"first"[..]),
            false,
            Some([7; 16]),
            Some(p)
        ));
        told(&store, NAME, Some(p));
        assert!(store.keep(NAME, Arc::from(&b"second"[..]), true, None, Some(p)));
        written(dir.path(), NAME, b"second");
        told(&store, NAME, None);
    }
}
