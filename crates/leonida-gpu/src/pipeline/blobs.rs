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

use leonida_pipeline::generations;
use windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1;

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
    /// The Direct3D 12 runtime, where it is not the one Mandy ships ([`crate::d3d12_runtime::other`]): a blob made by
    /// one is refused by another.
    pub(crate) runtime: Option<[u16; 4]>,
}

impl BlobScope {
    /// The card `desc` describes with the driver `driver`, on the Direct3D 12 runtime this process runs on. `None`
    /// where the driver's version is not known (0). To be asked with a device made.
    pub(crate) fn of(desc: &DXGI_ADAPTER_DESC1, driver: i64) -> Option<BlobScope> {
        if driver == 0 {
            return None;
        }
        let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        Some(BlobScope {
            description: String::from_utf16_lossy(&desc.Description[..len]),
            vendor: desc.VendorId,
            device: desc.DeviceId,
            subsystem: desc.SubSysId,
            revision: desc.Revision,
            driver: driver as u64,
            runtime: crate::d3d12_runtime::other(),
        })
    }

    /// `blobs-<vendor>-<device>-<driver>-<hash>`: the ids and the driver's
    /// version to be read by a person, and a hash of all of it (the
    /// description, subsystem and revision included) to tell apart two cards
    /// of one model and make, and two Direct3D 12 runtimes: with the one
    /// Mandy ships the name is what it was before the runtime was in it.
    pub(crate) fn folder(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(self.description.as_bytes());
        for word in [self.vendor, self.device, self.subsystem, self.revision] {
            h.update(&word.to_le_bytes());
        }
        h.update(&self.driver.to_le_bytes());
        if let Some(runtime) = self.runtime {
            h.update(&crate::d3d12_runtime::bytes(runtime));
        }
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
                let file = file_of(dir, name);
                std::fs::metadata(&file).is_ok_and(|m| {
                    let kept = m.is_file() && m.len() > HEAD as u64;
                    if kept {
                        looked_at(&file, Some(&m));
                    }
                    kept
                })
            })
    }

    /// The blob kept under `name`.
    pub(super) fn read(&self, name: &str) -> Found {
        if let Some(blob) = self.waiting().get(name) {
            return Found::Blob(blob.clone());
        }
        let Some(dir) = &self.dir else { return Found::Absent };
        let began = Instant::now();
        let file = file_of(dir, name);
        let found = match std::fs::read(&file) {
            Ok(bytes) => blob_in(&bytes).map_or(Found::Damaged, |blob| Found::Blob(Arc::from(blob))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Found::Absent,
            Err(_) => Found::Damaged,
        };
        STATS.read.add(began.elapsed());
        if matches!(found, Found::Blob(_)) {
            looked_at(&file, None);
        }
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

/// Leonida: in a precompile of a new version (runtime-only, seconds since 1970: when that version's precompile first
/// began): a blob it makes use of is dated now, so that the ones no pipeline of this version names keep an older date
/// and are removed at its end ([`remove_unnamed`]).
pub(super) const SINCE: &str = "LEONIDA_BLOBS_SINCE";

/// Dates the blob `file` now if a precompile asks for it ([`SINCE`]) and its date is from before.
fn looked_at(file: &Path, meta: Option<&std::fs::Metadata>) {
    let Some(since) = std::env::var(SINCE).ok().and_then(|s| s.parse::<u64>().ok()) else { return };
    let at = match meta {
        Some(meta) => meta.modified(),
        None => std::fs::metadata(file).and_then(|m| m.modified()),
    };
    if at.is_ok_and(|at| crate::cache_generations::secs(at) < since)
        && let Ok(file) = std::fs::OpenOptions::new().write(true).open(file)
    {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// Removes under the blob folder `dir` the blobs dated before `since`: after a precompile that went over every
/// pipeline with [`SINCE`] set, those no pipeline of this version names. Only files of a blob's name in the store's own
/// folders ([`is_blob_entry`]), nothing through a link or a junction. Their count and bytes.
pub(super) fn remove_unnamed(dir: &Path, since: u64) -> (usize, u64) {
    let plain = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.is_symlink());
    if !plain(dir) {
        return (0, 0);
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return (0, 0) };
    let fans: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| Some((e.file_name().to_str()?.to_owned(), e.path())))
        .filter(|(name, path)| is_blob_entry(&[name], true) && plain(path))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let one = || {
        let (mut files, mut bytes) = (0, 0);
        while let Some((fan, path)) = fans.get(next.fetch_add(1, Ordering::Relaxed)) {
            let Ok(blobs) = std::fs::read_dir(path) else { continue };
            for blob in blobs.flatten() {
                let name = blob.file_name();
                let Some(name) = name.to_str() else { continue };
                let Ok(meta) = blob.metadata() else { continue };
                if meta.is_file()
                    && name.ends_with(".pso")
                    && is_blob_entry(&[fan, name], false)
                    && meta.modified().is_ok_and(|at| crate::cache_generations::secs(at) < since)
                    && std::fs::remove_file(blob.path()).is_ok()
                {
                    files += 1;
                    bytes += meta.len();
                }
            }
        }
        (files, bytes)
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..4).map(|_| s.spawn(one)).collect();
        threads.into_iter().filter_map(|t| t.join().ok()).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
    })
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

/// Leonida: the pipelines folder's lock, held shared by this process once its tidy thread is done with it
/// ([`tidy_unused_folders`]): while it lives no other process removes a blob folder there.
static HOLDER: OnceLock<generations::Holder> = OnceLock::new();

/// Leonida: on the blobs' tidy thread, the blob folders beside `current` (this process's: never touched) that no
/// process used for [`GRACE`] are removed ([`remove_unused_folders`], under `LEONIDA_CACHE_CLEANUP`), then the
/// pipelines folder's lock is held shared for the rest of the run, the switch on or not (the precompile's processes,
/// started with it off, hold it too).
fn tidy_unused_folders(current: &Path) {
    let (Some(cache), Some(name)) = (current.parent(), current.file_name().and_then(|n| n.to_str())) else { return };
    if crate::cache_generations::cleanup_on() {
        let now = crate::cache_generations::secs(std::time::SystemTime::now());
        report_unused(cache, remove_unused_folders(cache, name, now));
    } else {
        tracing::debug!("pipeline blobs: LEONIDA_CACHE_CLEANUP=0, unused blob folders are kept");
    }
    match generations::hold(cache) {
        Ok(holder) => {
            let _ = HOLDER.set(holder);
        }
        Err(e) => tracing::debug!(error = %e, "pipeline blobs: the pipelines folder's lock is not held"),
    }
}

/// How long a blob folder of another card or driver goes unused before it is removed: seven days (the shader cache's
/// translators wait three). A folder removed costs a whole precompile when that card or driver comes back (an
/// external card, a second system, a driver put back); one kept longer holds up to a gigabyte for nothing.
const GRACE: u64 = 7 * 86_400;

/// Leonida: removes under the pipelines folder `cache` the blob folders other than `current` (this process's card
/// and driver) that no process used for [`GRACE`] at `now`: another card's (one taken out, an integrated GPU used
/// once, `LEONIDA_ADAPTER`), another driver's of this card (an update, or a driver put back later, a second system
/// on another driver) or of a second card of this model. Used: the later of the folder's mark (`generation.txt`, written when
/// a process opens its store) and the newest time a file or folder in it was changed; a folder without a mark (made by
/// a build before the marks) is judged by that time alone. Only a folder of the full name [`BlobScope::folder`] writes
/// ([`is_blob_folder`]), holding nothing but what the store writes ([`is_blob_entry`]): one with any other file, a
/// link or a junction is kept whole. With the protections of the shader cache's folders
/// (`leonida_pipeline::generations::sweep_unused`): nothing while another process holds the folder's lock, nothing
/// through a link or a junction, a folder with a file open in it kept whole, a folder entered meanwhile put back,
/// nothing at all when a time seen is ahead of the clock, and only bins of its own name holding blob folders alone.
/// Inside the current folder nothing is removed: whether a blob there is of an earlier naming cannot be known from
/// its name (a blob's name is the hash of its kind, root signature, code and state, the same under any build that
/// names that pipeline alike).
fn remove_unused_folders(cache: &Path, current: &str, now: u64) -> std::io::Result<generations::Swept> {
    generations::sweep_unused(
        cache,
        current,
        &generations::ByUse { folder: &is_blob_folder, entry: &is_blob_entry, now, grace: GRACE },
    )
}

/// Whether `name` is a blob folder's name of the full form [`BlobScope::folder`] writes:
/// `blobs-<4>-<4>-<16>-<12>` lowercase hex digits. A copy made by hand (`... - Copy`), another case, is not.
fn is_blob_folder(name: &str) -> bool {
    let mut parts = name.split('-');
    let (Some("blobs"), Some(vendor), Some(device), Some(driver), Some(hash), None) =
        (parts.next(), parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    [(vendor, 4), (device, 4), (driver, 16), (hash, 12)].iter().all(|&(part, len)| lower_hex(part, len))
}

fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Whether an entry of a blob folder (`parts`: its path inside the folder) is one the store writes: [`INDEX`], the
/// mark (`generation.txt`, and its temporary `generation.txt.tmp-<process>`), the folders of a name's first two hex
/// digits, and in them the blobs (`<32 hex>.pso`, [`file_of`]) and their temporary files (`.pso.tmp-<process>`,
/// [`write`]) of a name that starts with that folder's digits.
fn is_blob_entry(parts: &[&str], is_dir: bool) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match (parts, is_dir) {
        ([file], false) => {
            *file == INDEX
                || *file == generations::MARK
                || file.strip_prefix(generations::MARK).and_then(|rest| rest.strip_prefix(".tmp-")).is_some_and(digits)
        }
        ([fan], true) => lower_hex(fan, 2),
        ([fan, file], false) => {
            let (name, tmp) = match file.split_once(".pso") {
                Some((name, "")) => (name, None),
                Some((name, rest)) => (name, Some(rest)),
                None => return false,
            };
            lower_hex(name, 32)
                && name.starts_with(fan)
                && tmp.is_none_or(|rest| rest.strip_prefix(".tmp-").is_some_and(digits))
        }
        _ => false,
    }
}

/// The log lines of a [`remove_unused_folders`]: one INFO line with the folders removed and the megabytes freed.
fn report_unused(cache: &Path, swept: std::io::Result<generations::Swept>) {
    let swept = match swept {
        Ok(swept) => swept,
        Err(e) => {
            tracing::warn!(error = %e, folder = %cache.display(), "pipeline blobs: unused blob folders not removed");
            return;
        }
    };
    if swept.busy {
        tracing::info!(folder = %cache.display(), "pipeline blobs: another leonida uses this pipelines folder: unused blob folders are not removed this time");
        return;
    }
    if let Some(entry) = &swept.ahead {
        tracing::info!(folder = %cache.display(), entry = %entry, "pipeline blobs: a file in the pipelines folder is dated ahead of the clock: nothing is removed (the clock may be wrong)");
        return;
    }
    for name in &swept.foreign {
        tracing::info!(folder = %name, "pipeline blobs: a blob folder holds files the store does not write: kept whole");
    }
    for (folder, error) in &swept.refused {
        tracing::warn!(folder, error = %error, "pipeline blobs: an unused blob folder is in use or locked: nothing of it was removed");
    }
    for (folder, error) in &swept.unfinished {
        tracing::warn!(folder, error = %error, "pipeline blobs: an unused blob folder was not deleted whole: the rest is removed at a later start");
    }
    if swept.freed > 0 || !swept.removed.is_empty() {
        tracing::info!(
            folders = swept.removed.len(),
            removed = %swept.removed.join(", "),
            freed_mb = swept.freed >> 20,
            freed_bytes = swept.freed,
            kept = swept.kept,
            "pipeline blobs: blob folders of other cards or drivers unused for seven days removed"
        );
    } else {
        tracing::debug!(kept = swept.kept, "pipeline blobs: no unused blob folder to remove");
    }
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
                if let Some([a, b, c, d]) = scope.runtime {
                    tracing::warn!(
                        "pipeline blobs: this is not the Direct3D 12 runtime Mandy ships (D3D12\\D3D12Core.dll beside \
                         leonida.exe) but {a}.{b}.{c}.{d}: its blobs are kept in a folder of their own, and the pipelines \
                         are to be prepared again for it"
                    );
                }
                Some(cache.join(scope.folder()))
            });
            match &dir {
                Some(dir) => {
                    tracing::info!(folder = %dir.display(), "pipeline blobs: host pipelines are kept as blobs");
                    // Leonida: this folder's mark of use ([`remove_unused_folders`]), before anything is read in it.
                    if let (Some(cache), Some(name)) = (dir.parent(), dir.file_name().and_then(|n| n.to_str())) {
                        let now = crate::cache_generations::secs(std::time::SystemTime::now());
                        if let Err(e) = generations::enter(cache, name, crate::cache_generations::made_at(), now) {
                            tracing::debug!(error = %e, "pipeline blobs: this folder's mark of use is not written");
                        }
                    }
                    let dir = dir.clone();
                    let _ = std::thread::Builder::new().name("leonida-pipeline-blobs-tidy".into()).spawn(move || {
                        // Leonida: below the title's threads and the pipeline workers, its disk reads and writes too
                        // (background mode lowers the thread's I/O and memory priorities).
                        // SAFETY: plain calls on this thread.
                        unsafe {
                            use windows::Win32::System::Threading::{
                                GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_PRIORITY_LOWEST,
                            };
                            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
                        }
                        remove_temporaries(&dir);
                        tidy_unused_folders(&dir);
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
    let written = crate::disk::room(dir)
        .and_then(|()| path.parent().map_or(Ok(()), std::fs::create_dir_all))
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
            crate::disk::not_kept(&path, &e);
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
/// else the error. Adapted from a GPL-3.0 port (see docs/credits.md).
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

/// How many creations of a run are asked again for lack of memory: with the
/// pause before each, all of them together pause for a second at most.
pub(super) static SHORTAGE_RETRIES: AtomicU64 = AtomicU64::new(10);

/// The pause before that, on a pipeline worker; a title thread does not sleep.
pub(super) fn pause_for_memory() {
    if std::thread::current().name().is_some_and(|name| name.starts_with("leonida-pipelines-")) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `create`, asked once more if it failed with `E_OUTOFMEMORY` and `left`
/// still holds a retry, taken before the `pause`: a peak of memory in use
/// passes, the `None` kept for a refused pipeline does not (`super::make`).
/// The time the driver itself takes is not bounded.
pub(super) fn again_if_short<T>(
    left: &AtomicU64,
    removed_reason: impl Fn() -> windows::core::Result<()>,
    pause: impl FnOnce(),
    create: impl Fn() -> windows::core::Result<T>,
) -> windows::core::Result<T> {
    let error = match create() {
        Err(e) if e.code() == windows::Win32::Foundation::E_OUTOFMEMORY => e,
        made => return made,
    };
    if left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_err() {
        return Err(error);
    }
    pause();
    // Lost meanwhile: nothing more is asked, and the error is the removal's.
    if removed_reason().is_err() {
        return Err(creation_failure(error, &removed_reason));
    }
    create().inspect(|_| tracing::info!("pipeline creation: made when asked again, the driver had no memory for it"))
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
                // The driver's compiler faulted: not asked again in this run.
                Err(e) if super::compiler_guard::faulted(e.code()) => return Err(e),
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

    /// Leonida: the blob folders of the tests of [`remove_unused_folders`].
    const CURRENT: &str = "blobs-10de-2820-002000000010085c-2167387de750";
    const OLD: &str = "blobs-10de-2786-002000000010080a-aaaaaaaaaaaa";
    const RECENT: &str = "blobs-1002-73bf-0020000000100800-bbbbbbbbbbbb";
    const DAY: u64 = 86_400;

    fn now_secs() -> u64 {
        crate::cache_generations::secs(std::time::SystemTime::now())
    }

    /// A blob folder `name` under `cache` as the store fills it: the index, a blob and a blob being written.
    fn blob_folder(cache: &Path, name: &str) -> PathBuf {
        let dir = cache.join(name);
        std::fs::create_dir_all(dir.join("0f")).unwrap();
        std::fs::write(file_of(&dir, NAME), file_bytes(&[1u8; 4_096])).unwrap();
        std::fs::write(dir.join("0f").join(format!("{NAME}.pso.tmp-77")), b"cut").unwrap();
        std::fs::write(dir.join(INDEX), format!("{NAME} 00 1\n")).unwrap();
        dir
    }

    /// The folder of this card and driver is never removed, however old; one of another card used within seven days
    /// (its mark) is kept; one of another card unused for seven days is removed whole, its megabytes counted.
    #[test]
    fn unused_blob_folders_of_other_cards_are_removed_and_the_current_and_recent_ones_kept() {
        let cache = tempfile::tempdir().unwrap();
        let current = blob_folder(cache.path(), CURRENT);
        let old = blob_folder(cache.path(), OLD);
        // (an old mark: what decides is the newest of the mark and of the files' times)
        generations::enter(cache.path(), OLD, 1, 1).unwrap();
        let recent = blob_folder(cache.path(), RECENT);
        let later = now_secs() + 30 * DAY;
        generations::enter(cache.path(), RECENT, 1, later - 6 * DAY).unwrap();
        let old_bytes = generations::folder_bytes(&old);
        let swept = remove_unused_folders(cache.path(), CURRENT, later).unwrap();
        assert_eq!(swept.removed, [OLD]);
        assert_eq!(swept.freed, old_bytes);
        assert_eq!(swept.kept, 1);
        assert!(!old.exists());
        assert!(file_of(&recent, NAME).is_file());
        // The current folder's blobs, of this naming or an earlier one (not told apart): all kept.
        assert!(file_of(&current, NAME).is_file() && current.join(INDEX).is_file());
        assert!(current.join("0f").join(format!("{NAME}.pso.tmp-77")).is_file());
    }

    /// A folder without a mark (a build before the marks) is judged by the newest time of what it holds: just
    /// written, it is kept, also six days later; eight days later, removed.
    #[test]
    fn a_blob_folder_without_a_mark_is_judged_by_its_newest_file() {
        let cache = tempfile::tempdir().unwrap();
        let old = blob_folder(cache.path(), OLD);
        assert!(!old.join(generations::MARK).exists());
        for later in [DAY, 6 * DAY] {
            let swept = remove_unused_folders(cache.path(), CURRENT, now_secs() + later).unwrap();
            assert!(swept.removed.is_empty() && file_of(&old, NAME).is_file(), "{:?}", swept.removed);
        }
        let swept = remove_unused_folders(cache.path(), CURRENT, now_secs() + 8 * DAY).unwrap();
        assert_eq!(swept.removed, [OLD]);
    }

    /// A folder that holds a file the store does not write is kept whole, however old; so is a folder of another
    /// name (a copy made by hand, upper case), and a file of the pipelines folder itself.
    #[test]
    fn a_blob_folder_with_an_unknown_file_is_kept_whole() {
        let cache = tempfile::tempdir().unwrap();
        let mine = blob_folder(cache.path(), OLD);
        std::fs::write(mine.join("0f").join("notes.txt"), b"mine").unwrap();
        let other = blob_folder(cache.path(), RECENT);
        std::fs::write(other.join("photo.jpg"), b"mine").unwrap();
        let deeper = blob_folder(cache.path(), "blobs-8086-56a0-0020000000100801-cccccccccccc");
        std::fs::create_dir_all(deeper.join("0f").join("sub")).unwrap();
        let named_otherwise = [
            "blobs-10de-2786-002000000010080a-aaaaaaaaaaaa - Copy",
            "blobs-10DE-2786-002000000010080a-aaaaaaaaaaaa",
            "blobs-10de-2786-002000000010080a",
        ];
        for name in named_otherwise {
            blob_folder(cache.path(), name);
        }
        std::fs::write(cache.path().join("warm-done.txt"), b"x").unwrap();
        let swept = remove_unused_folders(cache.path(), CURRENT, now_secs() + 30 * DAY).unwrap();
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.foreign.len(), 3, "{:?}", swept.foreign);
        assert!(mine.join("0f").join("notes.txt").is_file() && file_of(&mine, NAME).is_file());
        assert!(other.join("photo.jpg").is_file() && file_of(&other, NAME).is_file());
        assert!(deeper.join("0f").join("sub").is_dir());
        for name in named_otherwise {
            assert!(file_of(&cache.path().join(name), NAME).is_file(), "{name}");
        }
        assert!(cache.path().join("warm-done.txt").is_file());
    }

    /// Only the store's own names count as its entries.
    #[test]
    fn the_store_s_entries_are_told_by_their_names() {
        let name = NAME;
        assert!(is_blob_entry(&["names.txt"], false));
        assert!(is_blob_entry(&["generation.txt"], false));
        assert!(is_blob_entry(&["generation.txt.tmp-123"], false));
        assert!(is_blob_entry(&["0f"], true));
        assert!(is_blob_entry(&["0f", &format!("{name}.pso")], false));
        assert!(is_blob_entry(&["0f", &format!("{name}.pso.tmp-42")], false));
        for (parts, dir) in [
            (vec!["names.txt"], true),
            (vec!["generation.txt.tmp-"], false),
            (vec!["generation.txt.tmp-1x"], false),
            (vec!["0F"], true),
            (vec!["0f"], false),
            (vec!["__"], true),
            (vec!["0f1"], true),
        ] {
            assert!(!is_blob_entry(&parts, dir), "{parts:?}");
        }
        for file in [
            format!("{name}.pso.bak"),
            format!("{name}.pso.tmp-"),
            format!("{name}.PSO"),
            format!("{}.pso", name.to_uppercase()),
            "1f1e2d3c4b5a69788796a5b4c3d2e1f0.pso".to_owned(),
            "0f1e2d3c4b5a69788796a5b4c3d2e1f.pso".to_owned(),
            "x.pso".to_owned(),
            "desktop.ini".to_owned(),
        ] {
            assert!(!is_blob_entry(&["0f", &file], false), "{file}");
        }
        assert!(!is_blob_entry(&["0f", &format!("{name}.pso")], true));
        assert!(!is_blob_entry(&["0f", &format!("{name}.pso"), "x"], false));
        assert!(is_blob_folder(CURRENT) && is_blob_folder(OLD));
        assert!(!is_blob_folder("blobs-10de-2820-002000000010085c-2167387de75") && !is_blob_folder("names.txt"));
    }

    /// Nothing through a junction: a pipelines folder that is one is not swept at all; a blob folder that is one,
    /// and a blob folder holding one, are left with what they point to.
    #[test]
    fn nothing_of_a_blob_folder_is_removed_through_a_junction() {
        let cache = tempfile::tempdir().unwrap();
        let junction = |link: &Path, target: &Path| {
            let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
            assert!(made.status.success(), "mklink: {made:?}");
        };
        let real = cache.path().join("real");
        let behind = blob_folder(&real, OLD);
        let linked_root = cache.path().join("pipelines-link");
        junction(&linked_root, &real);
        let later = now_secs() + 30 * DAY;
        assert!(remove_unused_folders(&linked_root, CURRENT, later).is_err());
        assert!(file_of(&behind, NAME).is_file());

        let pipelines = cache.path().join("pipelines");
        std::fs::create_dir_all(&pipelines).unwrap();
        junction(&pipelines.join(RECENT), &behind);
        let holding = blob_folder(&pipelines, "blobs-8086-56a0-0020000000100801-cccccccccccc");
        let fan_target = cache.path().join("fan");
        std::fs::create_dir_all(&fan_target).unwrap();
        std::fs::write(fan_target.join(format!("{NAME}.pso")), b"behind").unwrap();
        junction(&holding.join("1a"), &fan_target);
        let swept = remove_unused_folders(&pipelines, CURRENT, later).unwrap();
        assert!(swept.removed.is_empty(), "{:?}", swept.removed);
        assert_eq!(swept.foreign, ["blobs-8086-56a0-0020000000100801-cccccccccccc"]);
        assert!(file_of(&behind, NAME).is_file() && fan_target.join(format!("{NAME}.pso")).is_file());
        assert!(file_of(&holding, NAME).is_file());
        // (the junctions themselves, not what they point to)
        for link in [pipelines.join(RECENT), holding.join("1a"), linked_root] {
            std::fs::remove_dir(link).unwrap();
        }
    }

    /// With another process on the pipelines folder (its lock held shared), nothing is removed; once it is gone, the
    /// unused folder is.
    #[test]
    fn no_blob_folder_is_removed_while_another_process_holds_the_pipelines_folder() {
        let cache = tempfile::tempdir().unwrap();
        let old = blob_folder(cache.path(), OLD);
        let other = generations::hold(cache.path()).unwrap();
        let later = now_secs() + 30 * DAY;
        let swept = remove_unused_folders(cache.path(), CURRENT, later).unwrap();
        assert!(swept.busy && swept.removed.is_empty() && file_of(&old, NAME).is_file());
        drop(other);
        assert_eq!(remove_unused_folders(cache.path(), CURRENT, later).unwrap().removed, [OLD]);
    }

    /// A folder whose mark says it was used within the wait is kept without being gone through: what it holds is not
    /// read (a file the store does not write in it does not even make it foreign).
    #[test]
    fn a_blob_folder_used_by_its_mark_is_not_gone_through() {
        let cache = tempfile::tempdir().unwrap();
        let recent = blob_folder(cache.path(), RECENT);
        std::fs::write(recent.join("photo.jpg"), b"mine").unwrap();
        let later = now_secs() + 30 * DAY;
        generations::enter(cache.path(), RECENT, 1, later - DAY).unwrap();
        let swept = remove_unused_folders(cache.path(), CURRENT, later).unwrap();
        assert!(swept.removed.is_empty() && swept.foreign.is_empty(), "{:?} {:?}", swept.removed, swept.foreign);
        assert_eq!(swept.kept, 1);
        assert!(file_of(&recent, NAME).is_file() && recent.join("photo.jpg").is_file());
    }

    /// Only a bin of the exact name the sweep gives (`.trash-<process>-<n>`) holding blob folders alone is emptied; a
    /// bin of another name, or holding a file, a folder of another name or a blob folder with another file, is kept.
    #[test]
    fn only_a_bin_of_ours_holding_blob_folders_is_emptied() {
        let cache = tempfile::tempdir().unwrap();
        let ours = cache.path().join(".trash-123-0");
        blob_folder(&ours, OLD);
        let empty = cache.path().join(".trash-123-4");
        std::fs::create_dir_all(&empty).unwrap();
        let kept: Vec<PathBuf> = [".trash-abc", ".trash-123", ".trash-123-0-1", ".trash-12x-0", ".trash-7-1", ".trash-7-2", ".trash-7-3", ".trash-7-5"]
            .iter()
            .map(|name| cache.path().join(name))
            .collect();
        for bin in &kept[..4] {
            blob_folder(bin, OLD);
        }
        std::fs::create_dir_all(&kept[4]).unwrap();
        std::fs::write(kept[4].join("photo.jpg"), b"mine").unwrap();
        std::fs::create_dir_all(kept[5].join("notes")).unwrap();
        blob_folder(&kept[6], OLD);
        std::fs::write(kept[6].join(OLD).join("photo.jpg"), b"mine").unwrap();
        blob_folder(&kept[7], "blobs-10de-2786-002000000010080a-aaaaaaaaaaaa - Copy");
        let swept = remove_unused_folders(cache.path(), CURRENT, now_secs()).unwrap();
        assert!(!ours.exists() && !empty.exists());
        assert!(swept.freed >= 4_096, "{}", swept.freed);
        for bin in &kept {
            assert!(bin.is_dir(), "{} must stay", bin.display());
        }
        assert!(kept[4].join("photo.jpg").is_file() && kept[6].join(OLD).join("photo.jpg").is_file());
        let mut foreign = swept.foreign.clone();
        foreign.sort();
        assert_eq!(foreign, [".trash-7-1", ".trash-7-2", ".trash-7-3", ".trash-7-5"]);
    }

    /// A time ahead of the clock by more than a few minutes (a file of the pipelines folder, a mark, a file in a blob
    /// folder): nothing is removed, an old folder and a bin of ours included.
    #[test]
    fn nothing_is_removed_when_a_time_is_ahead_of_the_clock() {
        let ahead = |path: &Path, secs: u64| {
            let at = std::time::UNIX_EPOCH + Duration::from_secs(secs);
            std::fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
        };
        let later = now_secs() + 30 * DAY;
        let check = |cache: &Path, what: &str| {
            let swept = remove_unused_folders(cache, CURRENT, later).unwrap();
            assert!(swept.ahead.is_some(), "{what}");
            assert!(swept.removed.is_empty() && swept.freed == 0, "{what}: {:?}", swept.removed);
            assert!(file_of(&cache.join(OLD), NAME).is_file(), "{what}");
            assert!(cache.join(".trash-1-0").join(OLD).is_dir(), "{what}");
        };
        let fill = || {
            let cache = tempfile::tempdir().unwrap();
            blob_folder(cache.path(), OLD);
            blob_folder(&cache.path().join(".trash-1-0"), OLD);
            cache
        };
        // A file of the pipelines folder, ten days ahead.
        let cache = fill();
        std::fs::write(cache.path().join("warm-done.txt"), b"x").unwrap();
        ahead(&cache.path().join("warm-done.txt"), later + 10 * DAY);
        check(cache.path(), "a file of the pipelines folder");
        // A mark ahead.
        let cache = fill();
        generations::enter(cache.path(), RECENT, 1, later + DAY).unwrap();
        check(cache.path(), "a mark");
        // A blob in another folder ahead.
        let cache = fill();
        let other = blob_folder(cache.path(), RECENT);
        ahead(&file_of(&other, NAME), later + DAY);
        check(cache.path(), "a blob");
        // A minute ahead is a clock a little off: the old folder goes.
        let cache = fill();
        std::fs::write(cache.path().join("warm-done.txt"), b"x").unwrap();
        ahead(&cache.path().join("warm-done.txt"), later + 60);
        let swept = remove_unused_folders(cache.path(), CURRENT, later).unwrap();
        assert!(swept.ahead.is_none());
        assert_eq!(swept.removed, [OLD]);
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

    /// An earlier driver's folder of this card (a driver put back later, a second system on it) is no longer removed
    /// at once: like any other card's or driver's, after seven days unused; a second card of the same model and driver
    /// and a copy made by hand stay as long.
    #[test]
    fn an_earlier_drivers_folder_of_this_card_waits_like_the_others() {
        let cache = tempfile::tempdir().unwrap();
        let current = "blobs-10de-2820-002000000010085c-2167387de750";
        let earlier = "blobs-10de-2820-002000000010080a-0123456789ab";
        let twin = "blobs-10de-2820-002000000010085c-cccccccccccc";
        let hand_copy = "blobs-10de-2820-002000000010080a-0123456789ab - Copy";
        for name in [current, earlier, twin, hand_copy] {
            blob_folder(cache.path(), name);
        }
        for later in [0, 6 * DAY] {
            let swept = remove_unused_folders(cache.path(), current, now_secs() + later).unwrap();
            assert!(swept.removed.is_empty(), "{later}: {:?}", swept.removed);
        }
        for name in [current, earlier, twin, hand_copy] {
            assert!(file_of(&cache.path().join(name), NAME).is_file(), "{name}");
        }
        let swept = remove_unused_folders(cache.path(), current, now_secs() + 8 * DAY).unwrap();
        let mut removed = swept.removed.clone();
        removed.sort();
        assert_eq!(removed, [earlier, twin]);
        assert!(file_of(&cache.path().join(current), NAME).is_file());
        assert!(file_of(&cache.path().join(hand_copy), NAME).is_file());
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
            runtime: None,
        };
        assert_eq!(a.folder(), a.clone().folder());
        assert!(a.folder().starts_with("blobs-10de-2786-0020001000163b52-"));
        assert_ne!(a.folder(), BlobScope { driver: a.driver + 1, ..a.clone() }.folder());
        assert_ne!(a.folder(), BlobScope { subsystem: 1, ..a.clone() }.folder());
        assert_ne!(a.folder(), BlobScope { description: "another".into(), ..a.clone() }.folder());
        // Another Direct3D 12 runtime than Mandy's: a folder of its own, of a name the tidy knows; with Mandy's the
        // name 2.2.0 gave (no precompile is made again).
        let windows = BlobScope { runtime: Some([10, 0, 26100, 10068]), ..a.clone() };
        let next = BlobScope { runtime: Some([1, 621, 0, 0]), ..a.clone() };
        assert_ne!(a.folder(), windows.folder());
        assert_ne!(windows.folder(), next.folder());
        assert!(is_blob_folder(&windows.folder()));
        assert_eq!(a.folder(), "blobs-10de-2786-0020001000163b52-3941a90b4054");
        // The scope of a card has the runtime of this process in it.
        let card = DXGI_ADAPTER_DESC1 { VendorId: 0x10de, DeviceId: 0x2786, ..Default::default() };
        let next = Some([1, 621, 0, 0]);
        for runtime in [None, next] {
            let scope = crate::d3d12_runtime::with_other(runtime, || BlobScope::of(&card, 5)).unwrap();
            assert_eq!((scope.vendor, scope.device, scope.driver, scope.runtime), (0x10de, 0x2786, 5, runtime));
        }
        assert!(BlobScope::of(&card, 0).is_none());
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

    /// Of the blobs of an earlier version, the ones this version's precompile looked at are kept, the others removed;
    /// so are a file of another name and one of no blob folder. Without [`SINCE`] a look changes no date.
    #[test]
    fn what_a_new_versions_precompile_did_not_look_at_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Some(dir.path().to_owned()));
        let other = format!("{}{}", &NAME[..2], "f".repeat(30));
        for name in [NAME, other.as_str()] {
            assert!(store.keep(name, Arc::from(&b"old"[..]), false, None));
        }
        assert!(flush(Duration::from_secs(10)));
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(5 * 86_400);
        let beside = [dir.path().join("mine.pso"), file_of(dir.path(), NAME).with_file_name("mine.pso")];
        for file in &beside {
            std::fs::write(file, b"mine").unwrap();
        }
        for file in [file_of(dir.path(), NAME), file_of(dir.path(), &other)].iter().chain(&beside) {
            std::fs::OpenOptions::new().write(true).open(file).unwrap().set_modified(long_ago).unwrap();
        }
        let began = crate::cache_generations::secs(std::time::SystemTime::now()) - 2;
        let store = Store::new(Some(dir.path().to_owned()));
        assert!(store.has(&other) && store.has(NAME));
        assert!(std::fs::metadata(file_of(dir.path(), NAME)).unwrap().modified().unwrap() < long_ago + Duration::from_secs(9));
        // SAFETY: no other test reads this variable for a file older than it says.
        unsafe { std::env::set_var(SINCE, began.to_string()) };
        assert!(store.has(NAME));
        // SAFETY: as above.
        unsafe { std::env::remove_var(SINCE) };
        let bytes = std::fs::metadata(file_of(dir.path(), &other)).unwrap().len();
        assert_eq!(remove_unnamed(dir.path(), began), (1, bytes));
        assert!(store.has(NAME) && !store.has(&other));
        assert!(beside.iter().all(|f| f.is_file()));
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
    fn a_creation_short_of_memory_is_asked_again_once_while_retries_are_left() {
        use windows::Win32::Foundation::E_OUTOFMEMORY;
        use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_HUNG;
        // A driver failing with `code` the first `fails` times, its card there, or `lost` during the pause:
        // what came, the creations and whether it paused.
        let run = |left: &AtomicU64, lost: bool, code: windows::core::HRESULT, fails: u32| {
            let (asked, paused) = (std::cell::Cell::new(0), std::cell::Cell::new(false));
            let made = again_if_short(
                left,
                || if lost && paused.get() { Err(DXGI_ERROR_DEVICE_HUNG.into()) } else { Ok(()) },
                || paused.set(true),
                || {
                    asked.set(asked.get() + 1);
                    if asked.get() <= fails { Err(code.into()) } else { Ok(()) }
                },
            );
            (made.map_err(|e| e.code()), asked.get(), paused.get())
        };
        let left = AtomicU64::new(3);
        // A shortage that passes, one that lasts, another error.
        assert_eq!(run(&left, false, E_OUTOFMEMORY, 1), (Ok(()), 2, true));
        assert_eq!(run(&left, false, E_OUTOFMEMORY, 9), (Err(E_OUTOFMEMORY), 2, true));
        assert_eq!(run(&left, false, E_INVALIDARG, 9), (Err(E_INVALIDARG), 1, false));
        // The card there before the pause and lost after it: the removal's reason.
        assert_eq!(run(&left, true, E_OUTOFMEMORY, 9), (Err(DXGI_ERROR_DEVICE_HUNG), 1, true));
        // No retry left: asked once, no pause.
        assert_eq!(run(&left, false, E_OUTOFMEMORY, 1), (Err(E_OUTOFMEMORY), 1, false));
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
