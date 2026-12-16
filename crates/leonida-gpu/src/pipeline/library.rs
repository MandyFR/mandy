// Mandy's `crates/leonida-gpu/src/pipeline/library.rs`, as it was before the fork (tag avant-fork-0912).
//! Compiled host pipelines kept on disk, and the title pipelines worth
//! starting early (decision 0007, "Pipeline cache").
//!
//! 1. Eligible host pipelines are kept one blob each ([`super::blobs`]),
//!    named by a hash of all that its host description holds (the
//!    translated shaders' code, which changes when a translation does, our
//!    root signature, the graphics state). The blobs are kept under the
//!    cache folder, in a folder of the card and the driver; the driver
//!    refuses a blob of another adapter or driver, or of another
//!    description, and the pipeline is then made again. NVIDIA pipelines
//!    with static samplers are named by the places of their samplers too
//!    ([`super::places`]), or left to the driver's own cache.
//! 2. The title pipelines a run drew or dispatched with are listed by a key
//!    known when the title creates them (their shader containers and
//!    graphics state); the next run hands those to the workers at
//!    creation, during loading.
//!
//! Earlier builds kept the named host pipelines in one D3D12 pipeline
//! library (`host-pipelines.bin`, written whole at each save); its file is
//! removed once at the start ([`remove_old_library`]). The counters, the
//! early list and [`save`] are this module's.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Keeps the pipeline blobs and the early list in `dir` from now on. The first time, the file of the pipeline
/// library earlier builds kept there is removed ([`remove_old_library`]).
pub fn use_pipeline_cache(dir: PathBuf) {
    if DIR.set(dir).is_ok()
        && let Some(dir) = DIR.get()
    {
        remove_old_library(dir);
    }
}

/// The folder the pipelines are kept in.
pub(super) fn folder() -> Option<PathBuf> {
    DIR.get().cloned()
}

/// The files of the pipeline library earlier builds kept in the cache folder: the library, the one a save left
/// beside it for the next start, a save's staging file, and the warm-up's list of what the library held (tens of
/// MB). Nothing reads them any more.
const OLD_LIBRARY_FILES: [&str; 4] = ["host-pipelines.bin", "host-pipelines.next", "host-pipelines.tmp", "library-done.txt"];

/// Removes from `dir` the files of the pipeline library earlier builds kept ([`OLD_LIBRARY_FILES`]): one line
/// `info` with the bytes freed, one line `warn` for a file that could not be removed (nothing else depends on
/// it). The blobs and the lists beside them are left as they are. Gives the bytes freed.
fn remove_old_library(dir: &Path) -> u64 {
    // Once per cache folder ([`REMOVED_MARK`]): a folder shared with an older build (scripts run from two copies,
    // one LEONIDA_CACHE_DIR) gets its library back at each of that build's starts; it is then left, said once.
    let mark = dir.join(REMOVED_MARK);
    if mark.exists() {
        if dir.join(OLD_LIBRARY_FILES[0]).is_file() {
            tracing::info!("pipeline cache: a pipeline library is back beside the blobs (an older build uses this folder too): left as it is");
        }
        return 0;
    }
    if std::env::var_os("LEONIDA_PIPELINE_BLOBS").is_some_and(|v| v == "0") {
        tracing::info!("LEONIDA_PIPELINE_BLOBS=0 is not read any more: pipelines are kept as blobs");
    }
    let (mut freed, mut removed) = (0u64, Vec::new());
    for name in OLD_LIBRARY_FILES {
        let path = dir.join(name);
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if !meta.is_file() {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => {
                freed += meta.len();
                removed.push(name);
            }
            // Another instance started at the same time removed it first.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(
                error = %e,
                file = %path.display(),
                mb = meta.len() >> 20,
                "pipeline cache: the old pipeline library could not be removed (it is not used any more: it can be deleted by hand)"
            ),
        }
    }
    if !removed.is_empty() {
        tracing::info!(
            files = %removed.join(", "),
            freed_mb = freed >> 20,
            freed_bytes = freed,
            "pipeline cache: the old pipeline library removed (pipelines are kept as blobs)"
        );
    }
    // Marked once nothing of it is left; a file that could not be removed is tried again at the next start.
    if OLD_LIBRARY_FILES.iter().all(|name| !dir.join(name).is_file()) {
        let _ = std::fs::write(&mark, b"the old pipeline library was removed from this folder; pipelines are kept as blobs\n");
    }
    freed
}

/// Written beside the blobs once the old library is gone from the folder ([`remove_old_library`]).
const REMOVED_MARK: &str = "library-removed.txt";

/// Host pipelines created, made from their blob, and title pipelines
/// started at creation, since the start.
pub(crate) static MADE: AtomicU64 = AtomicU64::new(0);
pub(crate) static LOADED: AtomicU64 = AtomicU64::new(0);
/// Leonida: pipelines whose making took [`COMPILE_MS`] or more: compiled by the driver, not found in its cache
/// nor made from a blob. What the panel and the fps pill call "compiling" (the queue also holds pipelines
/// that load in a fraction of a millisecond).
pub(crate) static COMPILED: AtomicU64 = AtomicU64::new(0);
/// Leonida: of [`MADE`], those asked for by a name that was not kept (no blob), and those
/// with no name: left to the driver's own cache (a pipeline with static samplers whose places are not kept, see
/// [`super::places`]).
pub(crate) static MISSED: AtomicU64 = AtomicU64::new(0);
pub(crate) static UNNAMED: AtomicU64 = AtomicU64::new(0);
/// A making at least this long is taken for a compile: a pipeline the driver's cache has, or its blob, is
/// made in well under a millisecond.
const COMPILE_MS: u128 = 20;

/// Leonida: [`COMPILED`] counts `began`'s making when it took long enough to be a compile.
fn note_made(began: std::time::Instant) {
    note_took(began.elapsed());
}

/// Leonida: [`COMPILED`] counts a making that took `took`, when it took long enough to be a compile.
fn note_took(took: std::time::Duration) {
    if took.as_millis() >= COMPILE_MS {
        COMPILED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Kinds of [`name`] that wrap another name or name a check's pipeline: they leave [`SHAPE`] as it was.
const NOT_SHAPES: [&str; 2] = ["static samplers placed", "static sampler place"];
/// The bytes of a kind [`SHAPE`] keeps, at most.
const KIND_MOST: usize = 32;

std::thread_local! {
    /// Leonida: the shape of the last pipeline [`name`] named on this thread (a hash of its kind and shaders,
    /// not its root signature nor its state) and its kind, for the misses' report ([`note_miss`]). Plain data,
    /// no destructor.
    static SHAPE: std::cell::Cell<([u8; 16], [u8; KIND_MOST], usize)> =
        const { std::cell::Cell::new(([0; 16], [0; KIND_MOST], 0)) };
    /// Leonida: the title pipeline this thread makes a host pipeline for ([`making_title`]): 0 none, 1 one on the
    /// early list at the start of the run, 2 one new to it. Plain data, no destructor.
    static TITLE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// Leonida: the shape [`name`] last gave on this thread, and its kind; `None` before any.
pub(super) fn shape() -> Option<([u8; 16], String)> {
    let (shape, kind, len) = SHAPE.with(std::cell::Cell::get);
    (len > 0).then(|| (shape, String::from_utf8_lossy(&kind[..len.min(KIND_MOST)]).into_owned()))
}

/// Leonida: runs `f`, which makes the host pipeline of the title pipeline `key`, with the misses it meets
/// counted as that title pipeline's ([`note_miss`]).
pub(crate) fn making_title<T>(key: &str, f: impl FnOnce() -> T) -> T {
    TITLE.with(|t| t.set(if listed_at_start(key) { 1 } else { 2 }));
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            TITLE.with(|t| t.set(0));
        }
    }
    let _back = Back;
    f()
}

/// Misses reported at the end of a run, at most by name.
const MISSES_LISTED: usize = 20;
/// Misses kept for the report, at most (their shape and name).
const MISSES_MOST: usize = 100_000;

/// Leonida: this run's misses ([`MISSED`]): by the title pipeline they were made for (none, on the early list at
/// the start, new to it), the first [`MISSES_LISTED`] by kind and name, and each one's shape and name.
#[derive(Default)]
struct Misses {
    by_title: [u64; 3],
    listed: Vec<String>,
    shapes: Vec<([u8; 16], String)>,
}

static MISSES: Mutex<Option<Misses>> = Mutex::new(None);

/// Leonida: the pipeline named `name` was asked for and not kept: counted ([`MISSED`]) and noted for the report.
fn note_miss(name: &str) {
    MISSED.fetch_add(1, Ordering::Relaxed);
    let title = TITLE.with(std::cell::Cell::get);
    let shape = shape();
    let mut misses = MISSES.lock().unwrap_or_else(|e| e.into_inner());
    let misses = misses.get_or_insert_with(Misses::default);
    misses.by_title[usize::from(title.min(2))] += 1;
    if misses.listed.len() < MISSES_LISTED {
        let kind = shape.as_ref().map_or("?", |(_, kind)| kind.as_str());
        let title = ["no title pipeline", "title listed", "title new"][usize::from(title.min(2))];
        misses.listed.push(format!("{kind} {name} ({title})"));
    }
    if let Some((shape, _)) = shape
        && misses.shapes.len() < MISSES_MOST
    {
        misses.shapes.push((shape, name.to_owned()));
    }
}

/// Leonida: the report of this run's misses, one line: how many, for which title pipelines, how many have the
/// same kind and shaders kept by an earlier run under another name (with the blobs), and the first by name.
fn misses_text() -> String {
    let misses = MISSES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(misses) = misses.as_ref() else {
        return "none".to_owned();
    };
    let [none, listed, new] = misses.by_title;
    let elsewhere = match kept() {
        Some(Kept(store)) => match store.kept_elsewhere(&misses.shapes) {
            Some((n, first)) => {
                let first = first.map_or(String::new(), |(miss, other)| format!(", first {miss} was {other}"));
                format!("{n} of {} with the same kind and shaders kept by an earlier run under another name{first}", misses.shapes.len())
            }
            None => "no index of the blobs yet".to_owned(),
        },
        None => "no blob store".to_owned(),
    };
    format!(
        "{} (title pipeline new to the early list {new}, on it {listed}, none {none}); {elsewhere}; first: {}",
        none + listed + new,
        misses.listed.join("; ")
    )
}

std::thread_local! {
    /// Leonida: whether the last pipeline this thread asked [`pipeline`] for by name is kept now
    /// (made from its blob, or made and its blob kept), for `leonida warm`'s store ([`super::known::store`]). Plain
    /// data, no destructor.
    static LAST_KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Leonida: [`LAST_KEPT`], which goes back to false.
pub(crate) fn take_last_kept() -> bool {
    LAST_KEPT.with(|kept| kept.replace(false))
}

std::thread_local! {
    /// Leonida: how the last pipeline this thread asked [`pipeline`] for by name with the blobs on came: 0 not
    /// told, 1 made from its blob, 2 made without one; for the count of pipelines made again after they were let
    /// go (`super::make`, `LEONIDA_PIPELINE_RELEASE`). Plain data, no destructor.
    static LAST_CAME: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// Leonida: [`LAST_CAME`], which goes back to 0.
pub(crate) fn take_last_came() -> u8 {
    LAST_CAME.with(|came| came.replace(0))
}

std::thread_local! {
    /// Leonida: whether this thread only names pipelines ([`name_only`]): [`pipeline`] makes and loads nothing.
    /// Plain data, no destructor (a `thread_local` with one breaks the title's own thread-exit callback).
    static NAMING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Leonida: the first name [`name`] gave on each thread inside [`name_only`].
static NAMED: Mutex<Vec<(std::thread::ThreadId, String)>> = Mutex::new(Vec::new());

/// Puts the thread back to making pipelines, also when the naming panics.
struct Naming;

impl Drop for Naming {
    fn drop(&mut self) {
        NAMING.with(|n| n.set(false));
        let me = std::thread::current().id();
        NAMED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(of, _)| *of != me);
    }
}

/// Leonida: runs `f` with [`pipeline`] making and loading nothing on this thread, and gives the first
/// name `f` computed: the hash of the pipeline's translated code, root signature and state ([`name`]).
/// `leonida warm` marks what it made by that name, so a change of the translator remakes only the pipelines
/// whose translated code, root signature or state it changed: the driver keeps the others by what is in them.
/// After Darner's `name_only` (TrustNo1/Darner, GPL-3.0).
pub(crate) fn name_only(f: impl FnOnce()) -> Option<String> {
    NAMING.with(|n| n.set(true));
    let _back = Naming;
    f();
    let me = std::thread::current().id();
    let named = NAMED.lock().unwrap_or_else(|e| e.into_inner());
    named.iter().find(|(of, _)| *of == me).map(|(_, name)| name.clone())
}

/// Leonida: whether this thread is inside [`name_only`], or [`pipeline`] passed over a pipeline whose blob is
/// kept ([`unless_kept`]): no pipeline is made, and one refused there is not reported.
pub(crate) fn naming() -> bool {
    NAMING.with(std::cell::Cell::get) || PASSING.with(std::cell::Cell::get).1
}

std::thread_local! {
    /// Leonida: whether [`pipeline`] passes over a pipeline whose blob is kept on this thread ([`unless_kept`]),
    /// and whether it did. Plain data, no destructor.
    static PASSING: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((false, false)) };
}

/// Leonida: runs `f` with [`pipeline`] making no pipeline whose blob is kept ([`super::blobs::Store::has`]: a
/// cheap look, the file is not read): it fails at once, quietly ([`naming`]), and the rest of `f` makes nothing
/// either. Gives what `f` gave and whether a pipeline was passed over. For `leonida warm`
/// ([`super::known::store`]).
pub(crate) fn unless_kept<T>(f: impl FnOnce() -> T) -> (T, bool) {
    PASSING.with(|p| p.set((true, false)));
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            PASSING.with(|p| p.set((false, false)));
        }
    }
    let back = Back;
    let made = f();
    let passed = PASSING.with(std::cell::Cell::get).1;
    drop(back);
    (made, passed)
}

std::thread_local! {
    /// Leonida: whether [`pipeline`] makes on this thread only a pipeline whose blob is kept, from that blob
    /// ([`only_if_kept`]): 0 no, 1 yes, 2 yes and one with a blob kept was asked for. Plain data, no destructor.
    static PRESENTING: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// Leonida: runs `f` with [`pipeline`] making only the pipelines whose blob is kept, from their blob: one without a
/// blob kept (or without a name, or with no blob store) fails at once, quietly ([`naming`]), and nothing is
/// compiled for it. Gives what `f` gave, whether a pipeline was passed over for want of a blob, and whether one with
/// a blob kept was asked for (made from it, or not made: its blob refused and the making without it failed too, or the
/// device gone). For `leonida
/// warm`'s driver-blobs step ([`super::known::present`]): the driver sees each blob once before the game, and keeps
/// what it makes of it in its own cache for this executable.
pub(crate) fn only_if_kept<T>(f: impl FnOnce() -> T) -> (T, bool, bool) {
    PRESENTING.with(|p| p.set(1));
    PASSING.with(|p| p.set((false, false)));
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            PRESENTING.with(|p| p.set(0));
            PASSING.with(|p| p.set((false, false)));
        }
    }
    let back = Back;
    let made = f();
    let passed = PASSING.with(std::cell::Cell::get).1;
    let asked = PRESENTING.with(std::cell::Cell::get) == 2;
    drop(back);
    (made, passed, asked)
}

/// Leonida: inside [`only_if_kept`], whether the pipeline named `name` is passed over: no name, no blob store, or no
/// blob kept under it. The pass is noted ([`naming`] is true from then on, for the rest of `f`); one with a blob kept
/// is noted asked for.
fn presenting_without_blob(name: Option<&str>) -> bool {
    if PRESENTING.with(std::cell::Cell::get) == 0 {
        return false;
    }
    let kept = name.is_some_and(|name| kept().is_some_and(|Kept(store)| store.has(name)));
    if kept {
        PRESENTING.with(|p| p.set(2));
    } else {
        PASSING.with(|p| p.set((p.get().0, true)));
    }
    !kept
}
pub(crate) static EARLY: AtomicU64 = AtomicU64::new(0);
/// For the memory lines: the bytes of blobs the last save found written since the save before it.
pub(crate) static SAVED: AtomicU64 = AtomicU64::new(0);

/// The pipeline makings running now: thread, what (a making from a blob
/// or without), the pipeline, and since when (`crate::host::now_us`).
static CALLS: Mutex<Vec<(u32, &'static str, String, u64)>> = Mutex::new(Vec::new());

/// The longest [`label`] kept, in bytes (cut at a character).
const LABEL_MOST: usize = 240;

thread_local! {
    /// The pipeline this thread is making (its shaders), for [`CALLS`]: its bytes and their length. Plain
    /// data, no destructor (a `thread_local` with one breaks the title's own thread-exit callback, and the
    /// title's threads make pipelines too); a `String` here had one.
    static LABEL: std::cell::Cell<([u8; LABEL_MOST], usize)> = const { std::cell::Cell::new(([0; LABEL_MOST], 0)) };
}

/// Names the pipeline this thread makes next.
pub(crate) fn label(text: String) {
    let mut end = text.len().min(LABEL_MOST);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut bytes = [0; LABEL_MOST];
    bytes[..end].copy_from_slice(&text.as_bytes()[..end]);
    LABEL.with(|l| l.set((bytes, end)));
}

/// What [`label`] last named on this thread.
fn label_text() -> String {
    let (bytes, len) = LABEL.with(std::cell::Cell::get);
    String::from_utf8_lossy(&bytes[..len]).into_owned()
}

/// A pipeline making of this thread, listed in [`CALLS`] until dropped.
struct Call(u32, u64);

fn call(what: &'static str, name: &str) -> Call {
    let (thread, since) = (crate::host::thread_id(), crate::host::now_us());
    let label = label_text();
    CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((thread, what, format!("{name} {label}"), since));
    Call(thread, since)
}

impl Drop for Call {
    fn drop(&mut self) {
        CALLS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|c| (c.0, c.3) != (self.0, self.1));
    }
}

/// For the report when the host device is removed: the pipeline makings
/// running at that moment.
pub(crate) fn removal_note() -> String {
    use std::fmt::Write;
    let now = crate::host::now_us();
    let mut text = String::from("pipeline calls: ");
    let calls = CALLS.lock().unwrap_or_else(|e| e.into_inner());
    if calls.is_empty() {
        text.push_str("none running");
    }
    for (i, (thread, what, name, since)) in calls.iter().enumerate() {
        let _ = write!(
            text,
            "{}{what} of {name} running for {:.1} ms on thread {thread}",
            if i == 0 { "" } else { ", " },
            now.saturating_sub(*since) as f64 / 1000.0
        );
    }
    text
}

const EARLY_FILE: &str = "early-pipelines.txt";
/// Title pipelines listed for an early start, at most.
const EARLY_MAX: usize = 100_000;

/// Where this run keeps named host pipelines: the blobs.
#[derive(Clone, Copy)]
pub(super) struct Kept(&'static super::blobs::Store);

/// Where named host pipelines are kept, for what is kept beside title
/// pipelines ([`super::places`]); `None` while there is no host device.
pub(super) fn kept() -> Option<Kept> {
    super::blobs::store().map(Kept)
}

impl Kept {
    /// The pipeline kept as `name`, made from its blob by `create`; `None`
    /// if it is not there (or the driver refused it).
    pub(super) fn load(
        self,
        name: &str,
        create: impl FnOnce(Option<&[u8]>) -> windows::core::Result<ID3D12PipelineState>,
    ) -> Option<ID3D12PipelineState> {
        match self.0.read(name) {
            super::blobs::Found::Blob(blob) => {
                let _call = call("make from its blob", name);
                create(Some(&blob)).ok()
            }
            _ => None,
        }
    }

    /// Keeps `pso` as `name`: its blob handed to the writer, over a file there.
    pub(super) fn store(self, name: &str, pso: &ID3D12PipelineState) {
        if let Ok(blob) = super::blobs::blob_of(pso).map(Vec::into_boxed_slice)
            && !blob.is_empty()
        {
            self.0.keep(name, std::sync::Arc::from(blob), true, None);
        }
    }
}

/// A pipeline's name among the blobs: the hash of what its host
/// description holds.
pub(crate) fn name(kind: &str, root: &[u8], code: &[&[u8]], state: &str) -> String {
    let mut h = blake3::Hasher::new();
    for part in [kind.as_bytes(), root].into_iter().chain(code.iter().copied()).chain([state.as_bytes()]) {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    let name = h.finalize().to_hex()[..32].to_owned();
    if !NOT_SHAPES.contains(&kind) {
        SHAPE.with(|s| s.set(shape_of(kind, code)));
    }
    if NAMING.with(std::cell::Cell::get) {
        let me = std::thread::current().id();
        let mut named = NAMED.lock().unwrap_or_else(|e| e.into_inner());
        if !named.iter().any(|(of, _)| *of == me) {
            named.push((me, name.clone()));
        }
    }
    name
}

/// The shape of a pipeline of `kind` and `code` ([`SHAPE`]).
fn shape_of(kind: &str, code: &[&[u8]]) -> ([u8; 16], [u8; KIND_MOST], usize) {
    let mut h = blake3::Hasher::new();
    for part in [kind.as_bytes()].into_iter().chain(code.iter().copied()) {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    }
    let mut shape = [0; 16];
    shape.copy_from_slice(&h.finalize().as_bytes()[..16]);
    let mut end = kind.len().min(KIND_MOST);
    while !kind.is_char_boundary(end) {
        end -= 1;
    }
    let mut bytes = [0; KIND_MOST];
    bytes[..end].copy_from_slice(&kind.as_bytes()[..end]);
    (shape, bytes, end)
}

/// `blob` as a description's `CachedPSO`: none for `None`.
pub(crate) fn cached(blob: Option<&[u8]>) -> D3D12_CACHED_PIPELINE_STATE {
    blob.map_or_else(D3D12_CACHED_PIPELINE_STATE::default, |blob| D3D12_CACHED_PIPELINE_STATE {
        pCachedBlob: blob.as_ptr().cast(),
        CachedBlobSizeInBytes: blob.len(),
    })
}

/// `desc` with `blob` as its `CachedPSO`. A copy of its bits: the root
/// signature in it is a borrowed pointer (`ManuallyDrop`), released by
/// neither.
pub(crate) fn graphics_with(
    desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    blob: Option<&[u8]>,
) -> D3D12_GRAPHICS_PIPELINE_STATE_DESC {
    // SAFETY: see above; nothing in the description is dropped by the copy.
    let mut copy = unsafe { std::ptr::read(desc) };
    copy.CachedPSO = cached(blob);
    copy
}

/// As [`graphics_with`], for a compute description.
pub(crate) fn compute_with(
    desc: &D3D12_COMPUTE_PIPELINE_STATE_DESC,
    blob: Option<&[u8]>,
) -> D3D12_COMPUTE_PIPELINE_STATE_DESC {
    // SAFETY: as in `graphics_with`.
    let mut copy = unsafe { std::ptr::read(desc) };
    copy.CachedPSO = cached(blob);
    copy
}

/// The pipeline named `name`: made by `create` from its blob if one is kept
/// ([`super::blobs`]), else by `create(None)` and its blob kept. With no
/// name, or no blob store yet (no host device), it is made by
/// `create(None)` alone, kept nowhere. A creation that fails on `device`
/// gone (`super::blobs::creation_failure`) fails with the removal's code,
/// and is not tried again.
pub(crate) fn pipeline(
    device: &ID3D12Device,
    name: Option<&str>,
    create: impl Fn(Option<&[u8]>) -> windows::core::Result<ID3D12PipelineState>,
) -> windows::core::Result<ID3D12PipelineState> {
    // SAFETY: the status of the device the creation was asked of.
    pipeline_on(name, || unsafe { device.GetDeviceRemovedReason() }, create)
}

/// [`pipeline`] with the device's removal reason asked by `removed_reason`
/// (a device of its own for the tests).
fn pipeline_on(
    name: Option<&str>,
    removed_reason: impl Fn() -> windows::core::Result<()>,
    create: impl Fn(Option<&[u8]>) -> windows::core::Result<ID3D12PipelineState>,
) -> windows::core::Result<ID3D12PipelineState> {
    let create = |blob: Option<&[u8]>| {
        slow::told(blob.is_some(), || create(blob)).map_err(|e| super::blobs::creation_failure(e, &removed_reason))
    };
    if naming() {
        // Named only ([`name_only`]), or passed over ([`unless_kept`]): nothing is asked of the driver.
        return Err(windows::Win32::Foundation::E_ABORT.into());
    }
    if presenting_without_blob(name) {
        // Presented only from a blob kept ([`only_if_kept`]): nothing is compiled.
        return Err(windows::Win32::Foundation::E_ABORT.into());
    }
    if let Some(name) = name
        && let Some(Kept(store)) = kept()
    {
        return from_blobs(store, name, create);
    }
    MADE.fetch_add(1, Ordering::Relaxed);
    if name.is_none() {
        UNNAMED.fetch_add(1, Ordering::Relaxed);
    }
    let began = std::time::Instant::now();
    let made = create(None);
    note_made(began);
    made
}

/// What else the driver was making while one creation took long: a line for each that takes [`slow::LONG`] or more.
/// On an RTX 5090 (2026-12-16) a draw stood 1.73 s for a pipeline made from its blob, where they take 100 ms at most:
/// was the driver busy with another one?
mod slow {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    pub(super) const LONG: Duration = Duration::from_millis(250);

    /// The creations under way and the number begun since the start.
    #[derive(Default)]
    pub(super) struct Running {
        pub(super) now: Vec<(u64, Instant, bool)>,
        pub(super) begun: u64,
    }

    static RUNNING: Mutex<Running> = Mutex::new(Running { now: Vec::new(), begun: 0 });

    impl Running {
        /// One begins: its number, the others under way, those of them without a blob, and the time of the oldest.
        pub(super) fn begin(&mut self, at: Instant, from_blob: bool) -> (u64, usize, usize, Duration) {
            let compiling = self.now.iter().filter(|(_, _, blob)| !blob).count();
            let oldest = self.now.iter().map(|(_, began, _)| at.duration_since(*began)).max().unwrap_or_default();
            let others = self.now.len();
            self.begun += 1;
            self.now.push((self.begun, at, from_blob));
            (self.begun, others, compiling, oldest)
        }

        /// The one of that number ended: the others begun since, and those still under way.
        pub(super) fn end(&mut self, number: u64) -> (u64, usize) {
            self.now.retain(|(n, _, _)| *n != number);
            (self.begun - number, self.now.len())
        }
    }

    /// Ends the creation of that number however `create` ends.
    struct Ending(u64);
    impl Drop for Ending {
        fn drop(&mut self) {
            RUNNING.lock().unwrap_or_else(|e| e.into_inner()).end(self.0);
        }
    }

    /// Runs `create`, the driver's call alone.
    pub(super) fn told<T>(from_blob: bool, create: impl FnOnce() -> T) -> T {
        let began = Instant::now();
        let (number, others, compiling, oldest) =
            RUNNING.lock().unwrap_or_else(|e| e.into_inner()).begin(began, from_blob);
        let ending = Ending(number);
        let made = create();
        let took = began.elapsed();
        if took >= LONG {
            std::mem::forget(ending);
            let (since, still) = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).end(number);
            tracing::info!(
                ms = took.as_millis() as u64,
                from_blob,
                others_at_the_start = others,
                of_them_compiled = compiling,
                oldest_of_them_ms = oldest.as_millis() as u64,
                begun_meanwhile = since,
                still_under_way = still,
                thread = std::thread::current().name().unwrap_or("?"),
                "pipeline: one creation took long in the driver"
            );
        }
        made
    }
}

#[cfg(test)]
mod slow_tests {
    use super::slow::Running;
    use std::time::{Duration, Instant};

    #[test]
    fn a_creation_knows_the_others_around_it() {
        let mut running = Running::default();
        let start = Instant::now();
        let (first, others, _, _) = running.begin(start, false);
        assert_eq!(others, 0);
        let (second, others, compiling, oldest) = running.begin(start + Duration::from_millis(30), true);
        assert_eq!((others, compiling, oldest), (1, 1, Duration::from_millis(30)));
        assert_eq!(running.end(first), (1, 1));
        assert_eq!(running.end(second), (0, 0));
    }
}

/// [`pipeline`] with a name, in `store`: counted ([`MADE`], [`LOADED`], [`COMPILED`], [`take_last_kept`]).
fn from_blobs(
    store: &super::blobs::Store,
    name: &str,
    create: impl Fn(Option<&[u8]>) -> windows::core::Result<ID3D12PipelineState>,
) -> windows::core::Result<ID3D12PipelineState> {
    if PASSING.with(std::cell::Cell::get).0 && store.has(name) {
        PASSING.with(|p| p.set((true, true)));
        LAST_KEPT.with(|kept| kept.set(true));
        super::blobs::STATS.passed_over.fetch_add(1, Ordering::Relaxed);
        return Err(windows::Win32::Foundation::E_ABORT.into());
    }
    let began = std::time::Instant::now();
    let made = {
        let _call = call("make, from its blob if kept", name);
        super::blobs::make(store, name, shape().map(|(shape, _)| shape), &create, super::blobs::blob_of)
    };
    let (pso, came) = made?;
    match came {
        super::blobs::Came::FromBlob => {
            LOADED.fetch_add(1, Ordering::Relaxed);
            LAST_KEPT.with(|kept| kept.set(true));
            LAST_CAME.with(|c| c.set(1));
            crate::host::trail(|| {
                let label = label_text();
                format!("pipeline blobs: made {label} from its blob in {:.1} ms", began.elapsed().as_secs_f64() * 1e3)
            });
        }
        super::blobs::Came::Made { why, kept, took } => {
            MADE.fetch_add(1, Ordering::Relaxed);
            LAST_CAME.with(|c| c.set(2));
            note_miss(name);
            // The making alone: a disk read or a blob the driver refused is no compile.
            note_took(took);
            if kept {
                LAST_KEPT.with(|k| k.set(true));
            }
            crate::host::trail(|| {
                let label = label_text();
                format!("pipeline blobs: made {label} in {:.1} ms ({why})", began.elapsed().as_secs_f64() * 1e3)
            });
        }
    }
    Ok(pso)
}

/// Whether a pipeline with static samplers is kept as a blob under its
/// plain name: on every card but NVIDIA's. That driver restores a pipeline
/// with the places its static samplers had in the table of the process
/// that stored it; in a process that made static samplers in another order
/// it samples through others (a wrong filter or address mode). There such
/// pipelines are kept by the places of their samplers, or made by the
/// driver every run ([`super::places`]).
/// `LEONIDA_LIBRARY_STATIC_SAMPLERS=1`: under their plain names on NVIDIA
/// too, for comparison.
pub(super) fn allows_static_samplers(host: &crate::host::Host) -> bool {
    const NVIDIA: u32 = 0x10DE;
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| {
        host.adapter_vendor_id() != Some(NVIDIA)
            || std::env::var_os("LEONIDA_LIBRARY_STATIC_SAMPLERS").is_some_and(|value| value == "1")
    })
}

/// [`save`] now, whatever the time since the last.
pub(crate) fn save_now() {
    save(true);
}

/// The time between two saves a worker asks for after a pipeline (`LEONIDA_PIPELINE_SAVE_EVERY=<seconds>`; unset or
/// not a whole number: 20, as before; `0`: none, only the saves asked for `now`, at the end of the run and the
/// menu's). OreoFR 2026-12-09: on an RTX 4070 Laptop three of the six worst stalls of a 300 s autopilot run (887,
/// 217 and 239 ms) fell in the five seconds of one of these saves; the switch is there to measure it.
fn save_every() -> Option<std::time::Duration> {
    static EVERY: std::sync::OnceLock<Option<std::time::Duration>> = std::sync::OnceLock::new();
    *EVERY.get_or_init(|| save_every_for(std::env::var("LEONIDA_PIPELINE_SAVE_EVERY").ok().as_deref()))
}

fn save_every_for(value: Option<&str>) -> Option<std::time::Duration> {
    match value.map(str::trim).and_then(|v| v.parse::<u64>().ok()) {
        Some(0) => None,
        Some(s) => Some(std::time::Duration::from_secs(s)),
        None => Some(std::time::Duration::from_secs(20)),
    }
}

#[cfg(test)]
mod save_every_tests {
    use super::save_every_for;
    use std::time::Duration;

    #[test]
    fn the_save_interval_is_20_s_unless_set() {
        assert_eq!(save_every_for(None), Some(Duration::from_secs(20)));
        assert_eq!(save_every_for(Some("")), Some(Duration::from_secs(20)));
        assert_eq!(save_every_for(Some("soon")), Some(Duration::from_secs(20)));
        assert_eq!(save_every_for(Some(" 120 ")), Some(Duration::from_secs(120)));
        assert_eq!(save_every_for(Some("0")), None);
    }
}

/// Waits for the blob writer (`now`) and writes the early list beside the blobs if blobs were written or the
/// lists changed since the last save and [`save_every`] has passed (or `now`).
pub(crate) fn save(now: bool) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    // `LEONIDA_PIPELINE_SAVE_EVERY=0`: a worker's save after a pipeline is not made; only those asked for `now`.
    let Some(save_every) = save_every() else {
        if !now {
            return;
        }
        return save_with(now, &LAST, std::time::Duration::ZERO);
    };
    save_with(now, &LAST, save_every);
}

fn save_with(now: bool, last_save: &Mutex<Option<std::time::Instant>>, save_every: std::time::Duration) {
    let Some(dir) = DIR.get() else { return };
    // One save at a time: two write the same lists. A save that is not asked for `now` (a worker's, after a
    // pipeline) does not wait for one under way: the next one writes what it would have.
    static SAVING: Mutex<()> = Mutex::new(());
    let _one = if now {
        SAVING.lock().unwrap_or_else(|e| e.into_inner())
    } else {
        match SAVING.try_lock() {
            Ok(one) => one,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        }
    };
    {
        let mut last = last_save.lock().unwrap_or_else(|e| e.into_inner());
        // (While the book is made at the menu, not every 20 s.)
        let every = if super::make::precompiling() { save_every * 6 } else { save_every };
        if !now && last.is_some_and(|t| t.elapsed() < every) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    if let Err(e) = std::fs::create_dir_all(dir) {
        tracing::warn!(error = %e, "pipeline lists not saved");
        return;
    }
    // The writer writes the blobs; a save waits for it and writes the lists.
    if now {
        // At the end of a run, a while; while the book is made at the menu, or by `leonida warm`, as long as
        // the writer takes within a minute.
        let most = std::time::Duration::from_secs(if super::make::precompiling() { 60 } else { 15 });
        if !super::blobs::flush(most) {
            tracing::warn!(waited_s = most.as_secs(), "pipeline blobs: the writer has not written all it was given (what it has not written is made again by the next run)");
        }
        super::make::release_line();
    }
    static LAST_WRITTEN: AtomicU64 = AtomicU64::new(0);
    let written = super::blobs::written_bytes();
    let bytes = written.saturating_sub(LAST_WRITTEN.swap(written, Ordering::Relaxed));
    if !USED_CHANGED.swap(false, Ordering::Relaxed) && bytes == 0 {
        if now {
            // Nothing to write (a run whose pipelines were all kept): the summary all the same.
            tracing::info!(
                made = MADE.load(Ordering::Relaxed),
                missed = MISSED.load(Ordering::Relaxed),
                unnamed = UNNAMED.load(Ordering::Relaxed),
                compiled = COMPILED.load(Ordering::Relaxed),
                loaded = LOADED.load(Ordering::Relaxed),
                "pipeline blobs: nothing new to write: {}",
                super::blobs::summary()
            );
            tracing::info!("pipeline misses this run: {}", misses_text());
        }
        return;
    }
    SAVED.store(bytes, Ordering::Relaxed);
    // Through `used`: a process that asked for none yet (`leonida shaders`)
    // must not write the earlier runs' list over with nothing.
    let used: Vec<String> = used().iter().flatten().cloned().collect();
    let slow: Vec<String> = slow_ones().iter().flatten().map(|(key, ms)| format!("{key} {ms}")).collect();
    let written = write_atomically(&dir.join(SLOW_FILE), slow.join("\n").as_bytes())
        .and_then(|()| write_atomically(&dir.join(EARLY_FILE), used.join("\n").as_bytes()))
        // Beside them, the keys' settings, counts and times (`LEONIDA_PIPELINE_TAGS`).
        .and_then(|()| super::tags::take_text().map_or(Ok(()), |text| write_atomically(&dir.join(super::tags::FILE), text.as_bytes())));
    match written {
        Ok(()) => tracing::info!(
            written_bytes = bytes,
            early = used.len(),
            made = MADE.load(Ordering::Relaxed),
            missed = MISSED.load(Ordering::Relaxed),
            unnamed = UNNAMED.load(Ordering::Relaxed),
            compiled = COMPILED.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            started_early = EARLY.load(Ordering::Relaxed),
            "pipeline blobs saved: {}",
            super::blobs::summary()
        ),
        Err(e) => tracing::warn!(error = %e, "pipeline lists not saved"),
    }
    if now {
        tracing::info!("pipeline misses this run: {}", misses_text());
    }
}

/// Writes `bytes` to a temporary file beside `path`, then renames it over
/// `path`: a reader never sees a part. Serialised so concurrent worker and
/// shutdown saves do not race on the same staging file or target rename.
/// A rename refused while another process holds `path` (an antivirus, a
/// second start reading the lists) is tried again a few times
/// (`super::blobs::retried`); still refused, the temporary file goes and
/// the list there stays as it was. Adapted from a GPL-3.0 port (see
/// docs/credits.md).
fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomically_waiting(path, bytes, std::thread::sleep)
}

/// [`write_atomically`] with `wait` for the pauses between tries.
fn write_atomically_waiting(
    path: &std::path::Path,
    bytes: &[u8],
    wait: impl FnMut(std::time::Duration),
) -> std::io::Result<()> {
    use std::sync::atomic::AtomicU64;
    static WRITING: Mutex<()> = Mutex::new(());
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let _guard = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}-{n}", std::process::id()));
    let tmp = path.with_file_name(name);
    let res = std::fs::write(&tmp, bytes).and_then(|()| super::blobs::retried(|| std::fs::rename(&tmp, path), wait));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// How long each title pipeline that took long to make took, in ms (beside
/// the early list; a key may be there more than once).
const SLOW_FILE: &str = "slow-pipelines.txt";
/// A pipeline that takes this long is one ([`slow`]).
pub(crate) const SLOW_MS: u64 = 1000;
static SLOW: Mutex<Option<std::collections::HashMap<String, u64>>> = Mutex::new(None);

fn slow_ones() -> std::sync::MutexGuard<'static, Option<std::collections::HashMap<String, u64>>> {
    let mut slow = SLOW.lock().unwrap_or_else(|e| e.into_inner());
    if slow.is_none() {
        let listed = DIR.get().and_then(|d| std::fs::read_to_string(d.join(SLOW_FILE)).ok()).unwrap_or_default();
        *slow = Some(
            listed
                .lines()
                .filter_map(|l| l.split_once(' '))
                .filter_map(|(key, ms)| Some((key.to_owned(), ms.parse().ok()?)))
                .collect(),
        );
    }
    slow
}

/// Whether making the title pipeline with `key` took [`SLOW_MS`] in this or
/// an earlier run.
pub(crate) fn slow(key: &str) -> bool {
    slow_ones().as_ref().is_some_and(|s| s.contains_key(key))
}

/// The title pipeline with `key` took `ms` to make.
pub(crate) fn note_time(key: &str, ms: u64) {
    if ms < SLOW_MS {
        return;
    }
    let mut slow = slow_ones();
    let known = slow.get_or_insert_default().entry(key.to_owned()).or_insert(0);
    if ms > *known {
        *known = ms;
        // With the next save of the early list.
        USED_CHANGED.store(true, Ordering::Relaxed);
    }
}

/// Something beside the early list changed (`LEONIDA_PIPELINE_TAGS`): written with the next save.
pub(super) fn lists_changed() {
    USED_CHANGED.store(true, Ordering::Relaxed);
}

/// Title pipeline keys requested by draws or dispatches (this run and the last).
static USED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static USED_CHANGED: AtomicBool = AtomicBool::new(false);

fn used() -> std::sync::MutexGuard<'static, Option<HashSet<String>>> {
    let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
    if used.is_none() {
        let listed = DIR
            .get()
            .and_then(|d| std::fs::read_to_string(d.join(EARLY_FILE)).ok())
            .unwrap_or_default();
        let set: HashSet<String> = listed.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
        tracing::info!(pipelines = set.len(), "title pipelines to start early");
        let _ = EARLY_AT_START.set(set.clone());
        *used = Some(set);
    }
    used
}

/// Whether the title pipeline with `key` was requested in this or an earlier run.
///
/// `LEONIDA_EARLY_ALL=1`: every title pipeline is started at creation,
/// requested before or not, so that the driver's own cache holds it for
/// later runs.
pub(crate) fn wanted_early(key: &str) -> bool {
    static ALL: OnceLock<bool> = OnceLock::new();
    if *ALL.get_or_init(|| std::env::var_os("LEONIDA_EARLY_ALL").is_some_and(|v| v == "1")) {
        return true;
    }
    used().as_ref().is_some_and(|s| s.contains(key))
}

/// A draw or dispatch requested the title pipeline with `key`: whether it was
/// new to the early list (no earlier run, nor this one, drew with it).
pub(crate) fn note_used(key: &str) -> bool {
    let mut used = used();
    let set = used.get_or_insert_with(HashSet::new);
    // One hash of the key, under the lock: the insert tells whether it was there. A list at its
    // most takes no more keys and answers "not new" without hashing, as before the prefetch: only
    // the siblings (off by default) ask, and they need no answer once the list is full.
    if set.len() >= EARLY_MAX {
        return false;
    }
    let new = set.insert(key.to_owned());
    if new {
        USED_CHANGED.store(true, Ordering::Relaxed);
    }
    new
}

/// The early list as it was read at the start of the run.
static EARLY_AT_START: OnceLock<HashSet<String>> = OnceLock::new();

/// Whether the early list held `key` at the start of the run: a title pipeline an earlier run drew with.
fn listed_at_start(key: &str) -> bool {
    drop(used());
    EARLY_AT_START.get().is_some_and(|s| s.contains(key))
}

/// Whether the early list holds `key` (not counting `LEONIDA_EARLY_ALL`).
pub(crate) fn listed(key: &str) -> bool {
    used().as_ref().is_some_and(|s| s.contains(key))
}

/// The early list's keys, as of now.
pub(crate) fn early_keys() -> HashSet<String> {
    used().clone().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The label lives in a `thread_local` with no destructor, and is cut at
    /// a character past `LABEL_MOST` bytes.
    #[test]
    fn the_label_has_no_destructor_and_is_cut_at_a_character() {
        assert!(!std::mem::needs_drop::<([u8; LABEL_MOST], usize)>());
        label("[vertex 0123abcd, pixel 4567ef01]".to_owned());
        assert_eq!(label_text(), "[vertex 0123abcd, pixel 4567ef01]");
        let long = format!("{}é", "x".repeat(LABEL_MOST - 1));
        label(long);
        assert_eq!(label_text(), "x".repeat(LABEL_MOST - 1));
        label(String::new());
        assert_eq!(label_text(), "");
    }

    #[test]
    fn bypassing_the_library_calls_pipeline_creation() {
        let created = std::cell::Cell::new(false);
        let result = pipeline_on(None, || Ok(()), |blob| {
            assert!(blob.is_none(), "a blob for a pipeline without a name");
            created.set(true);
            Err(windows::core::Error::empty())
        });
        assert!(created.get());
        assert!(result.is_err());
    }

    #[test]
    fn names_change_with_what_goes_into_the_pipeline() {
        let a = name("graphics", b"root", &[b"vs", b"ps"], "state");
        assert_eq!(a, name("graphics", b"root", &[b"vs", b"ps"], "state"));
        assert_ne!(a, name("graphics", b"root", &[b"vs", b"ps2"], "state"));
        assert_ne!(a, name("graphics", b"root", &[b"vs", b"ps"], "state2"));
        assert_ne!(a, name("graphics", b"root2", &[b"vs", b"ps"], "state"));
        assert_ne!(a, name("mesh", b"root", &[b"vs", b"ps"], "state"));
        // Parts do not run into each other.
        assert_ne!(a, name("graphics", b"root", &[b"vsp", b"s"], "state"));
    }

    /// On the card: a compute pipeline made once is made from its blob the
    /// next time (in a store opened anew on the same folder, as the next run
    /// opens it), counted as loaded; the first making wrote its file.
    #[test]
    fn a_pipeline_is_made_from_its_blob_the_next_time() {
        let Some(host) = crate::host::host() else {
            eprintln!("no host GPU here; skipped");
            return;
        };
        eprintln!("blob test on {:?}, driver {:#x}", host.adapter_name().map(|a| a.0), host.driver());
        const SOURCE: &str = "RWByteAddressBuffer o : register(u0);
[numthreads(64, 1, 1)]
void main(uint3 i : SV_DispatchThreadID) { o.Store(4 * i.x, 7 * i.x + 3); }
";
        let code = crate::host::compile(SOURCE, windows::core::s!("main"), windows::core::s!("cs_5_1")).expect("compiled");
        let params = [D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        }];
        let (root, root_blob) = super::super::host::root_signature(&host.device, &params, &[], true).expect("a root signature");
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            // SAFETY: a borrowed pointer the description never releases.
            pRootSignature: unsafe { std::mem::transmute_copy(&root) },
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
            ..Default::default()
        };
        // A name no earlier run of the test used.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let name = name("blob test", &root_blob, &[&code], &stamp.to_string());
        let with_blob = std::cell::Cell::new(0);
        // SAFETY: the description points at live data, the blob lives through the call.
        let create = |blob: Option<&[u8]>| unsafe {
            with_blob.set(with_blob.get() + u32::from(blob.is_some()));
            host.device.CreateComputePipelineState(&compute_with(&desc, blob))
        };
        let dir = tempfile::tempdir().unwrap();
        let store = super::super::blobs::Store::new(Some(dir.path().to_owned()));
        from_blobs(&store, &name, create).expect("made");
        assert_eq!(with_blob.get(), 0, "a blob was there before the first making");
        assert!(super::super::blobs::flush(std::time::Duration::from_secs(10)), "the writer did not write the blob");
        let fan = dir.path().join(&name[..2]).join(format!("{name}.pso"));
        assert!(fan.is_file(), "no blob file at {}", fan.display());
        let next = super::super::blobs::Store::new(Some(dir.path().to_owned()));
        let loaded = LOADED.load(Ordering::Relaxed);
        from_blobs(&next, &name, create).expect("made again");
        assert_eq!(with_blob.get(), 1, "the second making was not handed the blob");
        assert!(LOADED.load(Ordering::Relaxed) > loaded, "the driver refused its own blob: made again instead");
        eprintln!("blob test: {}", super::super::blobs::summary());
    }

    #[test]
    fn concurrent_write_atomically_never_fails_or_truncates() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(EARLY_FILE);
        let threads: Vec<_> = (0..4)
            .map(|t| {
                let target = target.clone();
                std::thread::spawn(move || {
                    let payload = vec![b'a' + t as u8; 4096];
                    for _ in 0..30 {
                        write_atomically(&target, &payload).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let final_bytes = std::fs::read(&target).unwrap();
        assert_eq!(final_bytes.len(), 4096);
        assert!(final_bytes.iter().all(|&b| b == final_bytes[0]));
    }

    /// A list held open without sharing by another process: tried again,
    /// then given up with the list there kept whole and no temporary file
    /// left; let go between tries, written.
    #[test]
    fn a_held_list_is_tried_again_then_kept_as_it_was() {
        use std::os::windows::fs::OpenOptionsExt;
        let held = |path: &std::path::Path| {
            std::fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(EARLY_FILE);
        std::fs::write(&target, b"kept").unwrap();
        let holder = held(&target);
        let mut waits = 0;
        assert!(write_atomically_waiting(&target, b"new", |_| waits += 1).is_err());
        assert_eq!(waits, 3, "tried again before giving up");
        drop(holder);
        assert_eq!(std::fs::read(&target).unwrap(), b"kept");
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, [std::ffi::OsString::from(EARLY_FILE)], "a temporary file is left");
        let mut holder = Some(held(&target));
        write_atomically_waiting(&target, b"new", |_| drop(holder.take())).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    /// The old pipeline library's files go once, with what they held counted; the blobs, their index and
    /// the lists beside them stay as they were, so nothing is made again for them.
    #[test]
    fn the_old_library_is_removed_once_and_the_blobs_stay() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = dir.path().join("blobs-10de-2786-0020001000163b52-0123456789ab");
        std::fs::create_dir_all(blobs.join("0f")).unwrap();
        let kept = [
            blobs.join("0f").join("0f1e2d3c4b5a69788796a5b4c3d2e1f0.pso"),
            blobs.join("names.txt"),
            dir.path().join(EARLY_FILE),
            dir.path().join(SLOW_FILE),
            dir.path().join("known-pipelines.bin"),
            dir.path().join("warm-done.txt"),
        ];
        for (n, path) in kept.iter().enumerate() {
            std::fs::write(path, vec![b'k'; 10 + n]).unwrap();
        }
        std::fs::write(dir.path().join("host-pipelines.bin"), vec![1u8; 300_000]).unwrap();
        std::fs::write(dir.path().join("host-pipelines.next"), vec![2u8; 5_000]).unwrap();
        std::fs::write(dir.path().join("host-pipelines.tmp"), vec![3u8; 700]).unwrap();
        std::fs::write(dir.path().join("library-done.txt"), vec![4u8; 300]).unwrap();
        assert_eq!(remove_old_library(dir.path()), 306_000);
        for name in OLD_LIBRARY_FILES {
            assert!(!dir.path().join(name).exists(), "{name} is still there");
        }
        for (n, path) in kept.iter().enumerate() {
            assert_eq!(std::fs::read(path).unwrap(), vec![b'k'; 10 + n], "{} changed", path.display());
        }
        assert!(dir.path().join(REMOVED_MARK).is_file(), "the folder is marked once it is clean");
        // Once: a library an older build writes back into a shared folder is left as it is.
        std::fs::write(dir.path().join("host-pipelines.bin"), vec![1u8; 1_000]).unwrap();
        assert_eq!(remove_old_library(dir.path()), 0);
        assert!(dir.path().join("host-pipelines.bin").is_file());
    }

    #[test]
    fn a_folder_under_the_old_name_is_left_and_the_folder_is_marked() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("host-pipelines.bin")).unwrap();
        assert_eq!(remove_old_library(dir.path()), 0);
        assert!(dir.path().join("host-pipelines.bin").is_dir());
        // Nothing of the library is a file: the folder is marked all the same.
        assert!(dir.path().join(REMOVED_MARK).is_file());
    }
}
