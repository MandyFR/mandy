//! Compiled host pipelines kept on disk one file each: the driver's own blob
//! of a pipeline (`ID3D12PipelineState::GetCachedBlob`), handed back to the
//! driver when the same pipeline is made again (`CachedPSO`, a
//! `D3D12_CACHED_PIPELINE_STATE`). `LEONIDA_PIPELINE_BLOBS=1` (the default):
//! this store keeps the named host pipelines and the pipeline library
//! ([`super::library`]) is neither loaded nor saved. `LEONIDA_PIPELINE_BLOBS=0`:
//! the library, as before.
//!
//! Why: the library is one file written whole at every save (1.3 GB and
//! more), so it is not written while the title runs once it is larger than
//! `LEONIDA_LIBRARY_PLAY_SAVE_MB`, and a run that ends badly loses every
//! pipeline it compiled; its mapped pages read as zeros after a replace took
//! three runs' devices (72, 73, 82). A blob is written once, by itself,
//! shortly after its pipeline is made, and nothing written is written again
//! unless the driver refused it. The driver's own cache on disk (DXCache) is
//! left as it is, beside this one.
//!
//! - Names: those of the library ([`super::library::name`]), static samplers
//!   included: on NVIDIA a pipeline with static samplers is kept only under
//!   a name that holds their places, or not at all ([`super::places`]). A
//!   blob is handed back as it was stored, the same hazard as a library
//!   entry, so the same rule decides.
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
//!
//! The design (a file per pipeline, a head with a hash, one writer thread,
//! a map of what waits for it) follows larp (gamingwithhomie/larp,
//! GPL-3.0-or-later), crates/larp-gpu/src/pipeline/blobs.rs; the code here is
//! written for Leonida's library, names and static sampler rule.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Whether `LEONIDA_PIPELINE_BLOBS` turns the blob store on: anything but
/// `0`, `off` or `false`, unset included.
fn switch(value: Option<&OsStr>) -> bool {
    value.is_none_or(|v| {
        let v = v.to_string_lossy();
        let v = v.trim();
        !(v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false"))
    })
}

/// Whether named host pipelines are kept as blobs (`LEONIDA_PIPELINE_BLOBS`,
/// on by default; `0`: in the pipeline library, as before).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switch(std::env::var_os("LEONIDA_PIPELINE_BLOBS").as_deref()))
}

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
    /// left as it is.
    pub(super) fn keep(&self, name: &str, blob: Arc<[u8]>, replace: bool) {
        let mut waiting = self.waiting();
        if !replace && waiting.contains_key(name) {
            return;
        }
        waiting.insert(name.to_owned(), blob.clone());
        let Some(dir) = &self.dir else { return };
        let queued = STATS.queued.fetch_add(1, Ordering::Relaxed) + 1;
        STATS.queued_most.fetch_max(queued, Ordering::Relaxed);
        let job = Job { dir: dir.clone(), name: name.to_owned(), blob, replace, waiting: self.waiting.clone() };
        if !send(job) {
            waiting.remove(name);
            STATS.queued.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// This run's store: `None` while there is no host device, or with the
/// switch off.
pub(super) fn store() -> Option<&'static Store> {
    static STORE: OnceLock<Option<Store>> = OnceLock::new();
    if !on() {
        return None;
    }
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
                Some(dir) => tracing::info!(folder = %dir.display(), "pipeline blobs: host pipelines are kept as blobs (LEONIDA_PIPELINE_BLOBS=0: in the library)"),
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
                write(&job.dir, &job.name, &job.blob, job.replace);
                {
                    let mut waiting = job.waiting.lock().unwrap_or_else(|e| e.into_inner());
                    // Unless a later blob took the name meanwhile (a replace).
                    if waiting.get(&job.name).is_some_and(|b| Arc::ptr_eq(b, &job.blob)) {
                        waiting.remove(&job.name);
                    }
                }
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
/// is kept unless `replace`.
fn write(dir: &Path, name: &str, blob: &[u8], replace: bool) {
    let path = file_of(dir, name);
    if !replace && path.is_file() {
        STATS.there.fetch_add(1, Ordering::Relaxed);
        return;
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
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            if STATS.write_failed.fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!(error = %e, file = %path.display(), "pipeline blobs: a blob was not written (the next run makes that pipeline again)");
            }
        }
    }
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
    /// Blobs given to the writer and not written yet, and the most at once.
    queued: AtomicU64,
    queued_most: AtomicU64,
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
         waiting {} (at most {}); reads {}; writes {}; GetCachedBlob {}",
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
        STATS.read.text(),
        STATS.write.text(),
        STATS.get_blob.text(),
    )
}

/// How [`make`] got its pipeline.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Came {
    /// Made from its blob.
    FromBlob,
    /// Made without one (`why` not); `kept`: its blob is in the store now.
    Made { why: &'static str, kept: bool },
}

/// The pipeline named `name`: made by `create` from its blob if `store` has
/// one, else (or if the driver refuses the blob) by `create(None)`, its blob
/// (`blob_of`) then kept. Generic over the pipeline for the tests.
pub(super) fn make<T>(
    store: &Store,
    name: &str,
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
    STATS.without.add(began.elapsed());
    let asked = Instant::now();
    let blob = blob_of(&made);
    STATS.get_blob.add(asked.elapsed());
    let kept = match blob {
        Ok(blob) if !blob.is_empty() => {
            store.keep(name, Arc::from(blob), replace);
            true
        }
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
    Ok((made, Came::Made { why, kept }))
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
    fn the_switch_is_on_unless_turned_off() {
        assert!(switch(None));
        assert!(switch(Some(OsStr::new("1"))));
        assert!(switch(Some(OsStr::new("yes"))));
        assert!(!switch(Some(OsStr::new("0"))));
        assert!(!switch(Some(OsStr::new(" 0 "))));
        assert!(!switch(Some(OsStr::new("OFF"))));
        assert!(!switch(Some(OsStr::new("false"))));
    }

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
        store.keep(NAME, Arc::from(&b"first"[..]), false);
        written(dir.path(), NAME, b"first");
        assert!(store.has(NAME));
        // No temporary file is left beside it.
        let beside: Vec<_> = std::fs::read_dir(file_of(dir.path(), NAME).parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(beside, [OsStr::new(&format!("{NAME}.pso"))]);
        // Not written over unless asked.
        let began = Instant::now();
        while store.waiting().contains_key(NAME) {
            assert!(began.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        store.keep(NAME, Arc::from(&b"second"[..]), false);
        assert!(flush(Duration::from_secs(10)));
        assert_eq!(std::fs::read(file_of(dir.path(), NAME)).unwrap(), file_bytes(b"first"));
        store.keep(NAME, Arc::from(&b"third"[..]), true);
        written(dir.path(), NAME, b"third");
    }

    #[test]
    fn a_blob_waiting_for_the_writer_is_found() {
        // No folder: the blob only ever waits.
        let store = Store::new(None);
        assert!(!store.has(NAME));
        store.keep(NAME, Arc::from(&b"kept"[..]), false);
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
            came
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
        assert_eq!(driver.make(&store, b"driver A"), Came::Made { why: "no blob", kept: true });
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
        assert_eq!(driver.make(&store, b"driver B"), Came::Made { why: "its blob was refused", kept: true });
        assert_eq!(driver.calls(), ["compiled"]);
        written(dir.path(), NAME, b"driver B");
        // A damaged file: made, and written again.
        let path = file_of(dir.path(), NAME);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[HEAD] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        assert_eq!(driver.make(&store, b"driver B"), Came::Made { why: "its blob was damaged", kept: true });
        written(dir.path(), NAME, b"driver B");
        let store = Store::new(Some(dir.path().to_owned()));
        assert_eq!(driver.make(&store, b"driver B"), Came::FromBlob);
    }
}
