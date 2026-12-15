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
//!   writing) is removed when the store opens, once it is old enough
//!   ([`ABANDONED`]): the precompile's processes write in the same folder at
//!   once, and one starting up removed the others' files as they wrote them.
//! - Each blob written adds a line to [`INDEX`] in its folder: its name, a
//!   hash of its kind and shaders ([`super::library::shape`]) and the
//!   process. The end of a run tells from it how many of the run's misses
//!   have the same kind and shaders kept by an earlier run under another
//!   name (a name that moved between runs, or the same shaders in another
//!   state).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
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

/// The blobs of one card and driver.
pub(crate) struct Store {
    /// Their folder; `None`: kept in this process only (no cache folder, or
    /// the card or driver is not known).
    dir: Option<PathBuf>,
    /// Blobs not written yet (all of them without a folder), by name.
    waiting: Arc<Waiting>,
}

impl Store {
    pub(super) fn new(dir: Option<PathBuf>) -> Store {
        Store { dir, waiting: Arc::default() }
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
    /// left as it is. `shape`: for [`INDEX`]. False if it is not kept: the
    /// writer has [`QUEUED_MOST`] bytes waiting already (counted).
    pub(super) fn keep(&self, name: &str, blob: Arc<[u8]>, replace: bool, shape: Option<[u8; 16]>) -> bool {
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
        let job = Job { dir: dir.clone(), name: name.to_owned(), blob, replace, shape, waiting: self.waiting.clone() };
        if !send(job) {
            waiting.remove(name);
            STATS.queued.fetch_sub(1, Ordering::Relaxed);
            STATS.queued_bytes.fetch_sub(len, Ordering::Relaxed);
        }
        true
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

/// How long a temporary file ([`write`]) of another process goes unchanged before it is taken as left by a run that
/// ended while writing: a blob is written in milliseconds. (Leonida: up to 16 processes of a precompile write in the
/// folder at once, and each new one, every 40 pipelines, removed every other's temporary file as it opened its store;
/// the renames of those then failed with "access denied" (a file being deleted) or "not found", about 0.5 % of the
/// blobs of a precompile, made again by the game.)
const ABANDONED: Duration = Duration::from_secs(600);

/// Removes under `dir` the temporary files ([`write`]) of other processes
/// left by a run that ended while writing: unchanged for [`ABANDONED`].
fn remove_temporaries(dir: &Path) {
    let mine = format!(".tmp-{}", std::process::id());
    let Ok(fans) = std::fs::read_dir(dir) else { return };
    let mut removed = 0u32;
    let abandoned = |file: &std::fs::DirEntry| {
        file.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= ABANDONED))
    };
    for fan in fans.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
        let Ok(files) = std::fs::read_dir(fan.path()) else { continue };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if name.contains(".pso.tmp-")
                && !name.ends_with(&mine)
                && abandoned(&file)
                && std::fs::remove_file(file.path()).is_ok()
            {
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
    waiting: Arc<Waiting>,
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
                if write(&job.dir, &job.name, &job.blob, job.replace)
                    && let Some(shape) = job.shape
                {
                    index(&job.dir, &job.name, &shape);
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
        .and_then(|()| place(&tmp, &path, replace, std::thread::sleep));
    STATS.write.add(began.elapsed());
    match written {
        Ok(Placed::Renamed) => {
            STATS.written.fetch_add(1, Ordering::Relaxed);
            STATS.written_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            true
        }
        Ok(Placed::There) => {
            STATS.there.fetch_add(1, Ordering::Relaxed);
            false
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

/// How [`place`] put a written blob in place.
#[derive(Debug, PartialEq, Eq)]
enum Placed {
    /// Renamed over its name.
    Renamed,
    /// Not renamed, the file held: another process (or another run's
    /// writer) published the same name meanwhile and holds it open. That
    /// file, whole (it was renamed into place), is kept.
    There,
}

/// Renames the written `tmp` over `path`, tried again a few times while the
/// file is held ([`retried`], `wait` for the pauses). Still held: `tmp` is
/// removed and the file at `path` left as it is; when `path` now holds a
/// blob and `replace` is not asked, that is the blob ([`Placed::There`]),
/// else the error. Adapted from a GPL-3.0 port (see README.md, Credits).
fn place(tmp: &Path, path: &Path, replace: bool, wait: impl FnMut(Duration)) -> std::io::Result<Placed> {
    match retried(|| std::fs::rename(tmp, path), wait) {
        Ok(()) => Ok(Placed::Renamed),
        Err(e) => {
            let _ = std::fs::remove_file(tmp);
            // A file renamed into place is whole; an empty one is not a blob.
            if !replace && std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0) {
                Ok(Placed::There)
            } else {
                Err(e)
            }
        }
    }
}

/// Leonida: `op` (a rename), tried again after 25, 50 then 100 ms while it fails with "access denied" or a sharing
/// violation (`wait` for the pause): another process (an antivirus scanning the new file, a reader of the file it
/// replaces) holds one of the two files for a moment. Any other error at once.
pub(super) fn retried(mut op: impl FnMut() -> std::io::Result<()>, mut wait: impl FnMut(Duration)) -> std::io::Result<()> {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let mut pause = Duration::from_millis(25);
    for _ in 0..3 {
        match op() {
            Err(e) if matches!(e.raw_os_error(), Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)) => wait(pause),
            done => return done,
        }
        pause *= 2;
    }
    op()
}

/// Adds the line of the blob `name` of `shape` to [`INDEX`] under `dir` (on
/// the writer's thread): whole, at the file's end.
fn index(dir: &Path, name: &str, shape: &[u8; 16]) {
    use std::io::Write;
    let line = format!("{name} {} {}\n", hex(shape), std::process::id());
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
         waiting {} (at most {}; not kept, the writer behind: {}); reads {}; writes {}; GetCachedBlob {}",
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
    )
}

/// Whether `code` says the device is gone (removed, hung, reset, or its
/// driver failed): a creation on it fails again whatever is asked, so
/// nothing is tried a second time. A passing shortage of memory is not one.
pub(super) fn device_lost(code: windows::core::HRESULT) -> bool {
    use windows::Win32::Graphics::Dxgi::{
        DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DRIVER_INTERNAL_ERROR,
    };
    matches!(
        code,
        DXGI_ERROR_DEVICE_HUNG | DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET | DXGI_ERROR_DRIVER_INTERNAL_ERROR
    )
}

/// The error of a failed creation, `error`, or the device's removal reason
/// (`removed_reason`) when that says so: after a removal a creation can come
/// back with a generic error (`E_INVALIDARG`, `E_FAIL`) that would
/// otherwise be taken for a refused blob and tried again.
/// `DXGI_ERROR_DEVICE_REMOVED` is taken as it is, the device not asked. A
/// hung, reset or driver-failed code (the other [`device_lost`] codes) the
/// creation itself returns says the device is gone only if `removed_reason`
/// does not answer `S_OK`; with the device still there it is an ordinary
/// refusal (code `E_FAIL`, the creation's code in its message), so the
/// making without the blob and the one without the geometry stage are
/// still tried.
pub(super) fn creation_failure(
    error: windows::core::Error,
    removed_reason: impl FnOnce() -> windows::core::Result<()>,
) -> windows::core::Error {
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
    let code = error.code();
    if code == DXGI_ERROR_DEVICE_REMOVED {
        return error;
    }
    match removed_reason() {
        Ok(()) if device_lost(code) => {
            tracing::debug!(creation_error = %error, "pipeline creation: a device-lost code with the device still there, taken as a refusal");
            windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                format!("{error} ({:#010x}), the device still there: refused", code.0 as u32),
            )
        }
        Ok(()) => error,
        Err(reason) if device_lost(reason.code()) => reason,
        // Not S_OK: a device-lost code of the creation's is kept as it is.
        Err(reason) => {
            tracing::debug!(creation_error = %error, removal_reason = %reason, "pipeline creation: an unknown removal reason, the creation's error kept");
            error
        }
    }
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

/// The pipeline named `name`: made by `create` from its blob if `store` has
/// one, else (or if the driver refuses the blob, the device not gone:
/// [`device_lost`]) by `create(None)`, its blob
/// (`blob_of`) then kept (`shape` for [`INDEX`]). Generic over the pipeline
/// for the tests.
pub(super) fn make<T>(
    store: &Store,
    name: &str,
    shape: Option<[u8; 16]>,
    create: impl Fn(Option<&[u8]>) -> windows::core::Result<T>,
    blob_of: impl FnOnce(&T) -> windows::core::Result<Vec<u8>>,
) -> windows::core::Result<(T, Came)> {
    let (why, replace) = match store.read(name) {
        Found::Blob(blob) => {
            let began = Instant::now();
            match create(Some(&blob)) {
                Ok(made) => {
                    STATS.with_blob.add(began.elapsed());
                    return Ok((made, Came::FromBlob));
                }
                // The device is gone: made without the blob, it fails as well.
                Err(e) if device_lost(e.code()) => return Err(e),
                Err(e) => {
                    if note_refused(e.code()) {
                        tracing::info!(error = %e, "pipeline blobs: the driver refused a blob (another driver or card, or another description): its pipeline is made without it and the blob replaced; the summary line counts them by code");
                    }
                    ("its blob was refused", true)
                }
            }
        }
        Found::Absent => {
            STATS.absent.fetch_add(1, Ordering::Relaxed);
            ("no blob", false)
        }
        Found::Damaged => {
            STATS.damaged.fetch_add(1, Ordering::Relaxed);
            ("its blob was damaged", true)
        }
    };
    let began = Instant::now();
    let made = create(None)?;
    let took = began.elapsed();
    STATS.without.add(took);
    // The driver compiled it and may have mapped more of its own cache.
    crate::drivercache::uncached_pipeline_made();
    let asked = Instant::now();
    let blob = blob_of(&made);
    STATS.get_blob.add(asked.elapsed());
    let kept = match blob {
        Ok(blob) if !blob.is_empty() => store.keep(name, Arc::from(blob), replace, shape),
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
        assert!(store.keep(NAME, Arc::from(&b"first"[..]), false, None));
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
        store.keep(NAME, Arc::from(&b"second"[..]), false, None);
        assert!(flush(Duration::from_secs(10)));
        assert_eq!(std::fs::read(file_of(dir.path(), NAME)).unwrap(), file_bytes(b"first"));
        store.keep(NAME, Arc::from(&b"third"[..]), true, None);
        written(dir.path(), NAME, b"third");
    }

    #[test]
    fn a_blob_waiting_for_the_writer_is_found() {
        // No folder: the blob only ever waits.
        let store = Store::new(None);
        assert!(!store.has(NAME));
        store.keep(NAME, Arc::from(&b"kept"[..]), false, None);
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

    #[test]
    fn a_creation_failure_takes_the_removal_reason_only_when_the_device_is_gone() {
        use windows::Win32::Foundation::E_FAIL;
        use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED};
        // A healthy device: the creation's own error.
        let healthy = creation_failure(E_INVALIDARG.into(), || Ok(()));
        assert_eq!(healthy.code(), E_INVALIDARG);
        assert!(!device_lost(healthy.code()));
        // A generic error from a hung device: the removal's code.
        let hung = creation_failure(E_FAIL.into(), || Err(DXGI_ERROR_DEVICE_HUNG.into()));
        assert_eq!(hung.code(), DXGI_ERROR_DEVICE_HUNG);
        // An unknown answer to the question: the creation's error.
        let unknown = creation_failure(E_INVALIDARG.into(), || Err(E_FAIL.into()));
        assert_eq!(unknown.code(), E_INVALIDARG);
        // Already the removal: the device is not asked.
        let removed = creation_failure(DXGI_ERROR_DEVICE_REMOVED.into(), || panic!("asked after a removal"));
        assert_eq!(removed.code(), DXGI_ERROR_DEVICE_REMOVED);
    }

    #[test]
    fn a_device_lost_code_with_the_device_still_there_is_an_ordinary_refusal() {
        use windows::Win32::Foundation::E_FAIL;
        use windows::Win32::Graphics::Dxgi::{
            DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        };
        for code in [DXGI_ERROR_DRIVER_INTERNAL_ERROR, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_RESET] {
            // The device answers S_OK: a refusal, tried again without the blob.
            let asked = std::cell::Cell::new(false);
            let refused = creation_failure(code.into(), || {
                asked.set(true);
                Ok(())
            });
            assert!(asked.get(), "{code:?}: the device asked");
            assert_eq!(refused.code(), E_FAIL, "{code:?}");
            assert!(!device_lost(refused.code()), "{code:?}");
            // The device is gone: its reason.
            let gone = creation_failure(code.into(), || Err(DXGI_ERROR_DEVICE_REMOVED.into()));
            assert_eq!(gone.code(), DXGI_ERROR_DEVICE_REMOVED, "{code:?}");
            // An answer that is neither S_OK nor a removal: the creation's code.
            let unknown = creation_failure(code.into(), || Err(E_FAIL.into()));
            assert_eq!(unknown.code(), code, "{code:?}");
        }
        // Through `make`: the blob refused with the device there, made without it.
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        Driver(RefCell::new(Vec::new())).make(&store, b"driver A");
        written(dir.path(), NAME, b"driver A");
        let store = Store::new(Some(dir.path().to_owned()));
        let calls = RefCell::new(Vec::new());
        let (made, came) = make(
            &store,
            NAME,
            None,
            |blob| {
                calls.borrow_mut().push(blob.is_some());
                match blob {
                    Some(_) => Err(creation_failure(DXGI_ERROR_DEVICE_HUNG.into(), || Ok(()))),
                    None => Ok(7),
                }
            },
            |_| Ok(b"driver B".to_vec()),
        )
        .unwrap();
        assert_eq!(made, 7);
        assert!(matches!(came, Came::Made { why: "its blob was refused", .. }), "{came:?}");
        assert_eq!(calls.into_inner(), [true, false]);
    }

    #[test]
    fn a_blob_refused_by_a_gone_device_is_not_tried_again_without_it() {
        use windows::Win32::Graphics::Dxgi::{
            DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        };
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        Driver(RefCell::new(Vec::new())).make(&store, b"driver A");
        written(dir.path(), NAME, b"driver A");
        let path = file_of(dir.path(), NAME);
        let bytes = std::fs::read(&path).unwrap();
        for code in [
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DEVICE_HUNG,
            DXGI_ERROR_DRIVER_INTERNAL_ERROR,
        ] {
            let store = Store::new(Some(dir.path().to_owned()));
            let calls = RefCell::new(Vec::new());
            let made = make(
                &store,
                NAME,
                None,
                |blob| -> windows::core::Result<()> {
                    calls.borrow_mut().push(blob.is_some());
                    Err(code.into())
                },
                |_| panic!("no pipeline, no blob"),
            );
            assert_eq!(made.unwrap_err().code(), code);
            assert_eq!(calls.into_inner(), [true], "{code:?}: made once, from its blob");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "{code:?}: the file kept");
        }
    }

    #[test]
    fn a_blob_refused_for_memory_on_a_healthy_device_is_tried_again_without_it() {
        use windows::Win32::Foundation::E_OUTOFMEMORY;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        Driver(RefCell::new(Vec::new())).make(&store, b"driver A");
        written(dir.path(), NAME, b"driver A");
        let store = Store::new(Some(dir.path().to_owned()));
        let calls = RefCell::new(Vec::new());
        let (made, came) = make(
            &store,
            NAME,
            None,
            |blob| {
                calls.borrow_mut().push(blob.is_some());
                match blob {
                    Some(_) => Err(creation_failure(E_OUTOFMEMORY.into(), || Ok(()))),
                    None => Ok(7),
                }
            },
            |_| Ok(b"driver B".to_vec()),
        )
        .unwrap();
        assert_eq!(made, 7);
        assert!(matches!(came, Came::Made { why: "its blob was refused", .. }), "{came:?}");
        assert_eq!(calls.into_inner(), [true, false]);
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
        assert!(store.keep(NAME, Arc::from(&b"listed"[..]), false, Some([7; 16])));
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
        // Leonida: another process's file being written now (a precompile's processes write at once) stays.
        let writing = fan.join(format!("{NAME}.pso.tmp-2"));
        std::fs::write(&theirs, b"cut").unwrap();
        std::fs::write(&mine, b"mine").unwrap();
        std::fs::write(&writing, b"being written").unwrap();
        let old = std::time::SystemTime::now() - ABANDONED - Duration::from_secs(1);
        for file in [&theirs, &mine] {
            std::fs::File::options().write(true).open(file).unwrap().set_modified(old).unwrap();
        }
        remove_temporaries(dir.path());
        assert!(!theirs.exists());
        assert!(mine.exists());
        assert!(writing.exists(), "another process's file being written was removed");
        assert!(file_of(dir.path(), NAME).is_file());
    }

    /// Leonida: a rename that fails with "access denied" or a sharing violation is tried again, three times after
    /// pauses of 25, 50 and 100 ms; any other error, or success, ends it at once.
    #[test]
    fn a_rename_held_for_a_moment_is_tried_again() {
        use std::io::{Error, ErrorKind};
        for code in [5, 32] {
            let (mut tries, mut waits) = (0, Vec::new());
            let done = retried(
                || {
                    tries += 1;
                    if tries < 3 { Err(Error::from_raw_os_error(code)) } else { Ok(()) }
                },
                |d| waits.push(d.as_millis()),
            );
            assert!(done.is_ok(), "{code}");
            assert_eq!((tries, waits), (3, vec![25, 50]), "{code}");
        }
        let (mut tries, mut waits) = (0, Vec::new());
        let done = retried(
            || {
                tries += 1;
                Err(Error::from_raw_os_error(5))
            },
            |d| waits.push(d.as_millis()),
        );
        assert_eq!(done.unwrap_err().raw_os_error(), Some(5));
        assert_eq!((tries, waits), (4, vec![25, 50, 100]));
        let mut tries = 0;
        let done = retried(
            || {
                tries += 1;
                Err(Error::new(ErrorKind::NotFound, "gone"))
            },
            |_| panic!("no pause"),
        );
        assert_eq!(done.unwrap_err().kind(), ErrorKind::NotFound);
        assert_eq!(tries, 1);
    }

    /// A file held open without sharing, as by another process that has just
    /// published it: a rename over it fails.
    #[cfg(windows)]
    fn held(path: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap()
    }

    /// A blob another process published under the same name and still holds
    /// is taken as there: the temporary file goes, that blob stays whole.
    #[cfg(windows)]
    #[test]
    fn a_blob_published_meanwhile_and_held_is_kept_as_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blob");
        let tmp = dir.path().join("blob.tmp-1");
        std::fs::write(&path, b"theirs").unwrap();
        std::fs::write(&tmp, b"mine").unwrap();
        let holder = held(&path);
        let mut waits = 0;
        assert_eq!(place(&tmp, &path, false, |_| waits += 1).unwrap(), Placed::There);
        assert_eq!(waits, 3, "tried again before giving up");
        drop(holder);
        assert!(!tmp.exists(), "the temporary file is left");
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
    }

    /// A refused blob (`replace`) that cannot be written over: the error,
    /// the old file kept as it is and no temporary file left.
    #[cfg(windows)]
    #[test]
    fn a_held_blob_to_replace_is_an_error_and_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blob");
        let tmp = dir.path().join("blob.tmp-1");
        std::fs::write(&path, b"old").unwrap();
        std::fs::write(&tmp, b"new").unwrap();
        let holder = held(&path);
        assert!(place(&tmp, &path, true, |_| ()).is_err());
        drop(holder);
        assert!(!tmp.exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
    }

    /// Held for a moment only: the rename goes through at a later try.
    #[cfg(windows)]
    #[test]
    fn a_blob_held_for_a_moment_is_renamed_at_a_later_try() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blob");
        let tmp = dir.path().join("blob.tmp-1");
        std::fs::write(&path, b"old").unwrap();
        std::fs::write(&tmp, b"new").unwrap();
        let mut holder = Some(held(&path));
        assert_eq!(place(&tmp, &path, true, |_| drop(holder.take())).unwrap(), Placed::Renamed);
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(!tmp.exists());
    }

    /// An empty file at the name is no blob: the error, not a blob there.
    #[cfg(windows)]
    #[test]
    fn an_empty_file_held_at_the_name_is_not_taken_as_a_blob() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blob");
        let tmp = dir.path().join("blob.tmp-1");
        std::fs::write(&path, b"").unwrap();
        std::fs::write(&tmp, b"mine").unwrap();
        let holder = held(&path);
        assert!(place(&tmp, &path, false, |_| ()).is_err());
        drop(holder);
    }
}
