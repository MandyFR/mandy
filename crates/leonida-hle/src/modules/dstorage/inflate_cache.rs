//! Decoded plain zlib requests kept in memory for a while
//! (`LEONIDA_INFLATE_CACHE_MB`: megabytes, `0` for none; `auto`, the
//! default: by the PC's memory). Turning the camera asks for the same compressed blocks again
//! and again. Looked at before the store on disk (`super::store`). While the PC is short of
//! memory none is kept (`LEONIDA_RAM_RELIEF`, `leonida_gpu::on_ram_relief`).
//!
//! And what a failed plain zlib request from a file tries before it fails
//! (`LEONIDA_DSTORAGE_RETRY`, on by default): the record read again through
//! the file's own handle and inflated apart, with the four bytes after it
//! where a 64 KiB record of an archive lacks its checksum's end. Only a whole
//! stream whose checksum holds turns a failure into a success.
//! Source: `docs/credits.md`.
use super::{HRESULT, MEMORY_SOURCE, Request, Scratch, SourceBytes, ZLIB};
use std::cell::RefCell;
use std::collections::hash_map::Entry as MapEntry;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

const SHARDS: usize = 16;
const MIB: usize = 1 << 20;
const MAX_ENTRIES: usize = 4096;
const MAX_RECORD_BYTES: usize = 4 * MIB;
/// The longest record of an archive read again once it did not decode. Seldom, and its bytes are given back at once: it
/// may be longer than what the cache keeps (a record of 5.7 MiB, damaged only in the copy Windows kept in memory, failed
/// for good).
const MAX_RETRY_BYTES: usize = 16 * MIB;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Source {
    File {
        generation: u64,
        offset: u64,
        bytes: u32,
    },
    Memory([u8; 32]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    source: Source,
    size: u32,
}

#[derive(Default)]
struct Shard {
    used: usize,
    // Which bit marks a cold entry. Flip only when every entry is hot.
    cold: bool,
    referenced: usize,
    order: VecDeque<Key>,
    data: HashMap<Key, (Arc<Vec<u8>>, bool)>,
}

impl Shard {
    fn get(&mut self, key: &Key) -> Option<Arc<Vec<u8>>> {
        let (value, used) = self.data.get_mut(key)?;
        if *used == self.cold {
            *used = !self.cold;
            self.referenced += 1;
        }
        Some(value.clone())
    }

    // Second chance for frequently zoomed assets. A scan of unrelated world
    // data should evict cold entries first. One order entry per live key.
    fn insert(&mut self, key: Key, value: Arc<Vec<u8>>, budget: usize, retired: &mut Vec<Arc<Vec<u8>>>) {
        let cost = value.capacity();
        if cost > budget || self.data.contains_key(&key) {
            return;
        }
        while self.used + cost > budget || self.order.len() >= MAX_ENTRIES {
            // A full second-chance pass clears every reference and
            // leaves the queue in the same order. Do that in one step.
            if self.referenced == self.order.len() {
                self.cold = !self.cold;
                self.referenced = 0;
            }
            let Some(old) = self.order.pop_front() else {
                return;
            };
            if let MapEntry::Occupied(mut entry) = self.data.entry(old) {
                if entry.get().1 != self.cold {
                    entry.get_mut().1 = self.cold;
                    self.referenced -= 1;
                    self.order.push_back(old);
                    continue;
                }
                let (old, _) = entry.remove();
                self.used -= old.capacity();
                // If reserving the retirement list failed, fall back to the
                // original eviction without growing the list under the lock.
                if retired.len() < retired.capacity() {
                    retired.push(old);
                }
            }
        }
        self.order.push_back(key);
        self.used += cost;
        self.data.insert(key, (value, self.cold));
    }
}

thread_local! {
    static RETIRED: RefCell<Vec<Arc<Vec<u8>>>> = const { RefCell::new(Vec::new()) };
}

// Reserve before locking. At most one full shard can be retired per insert.
// The caller retains the new value even if a concurrent miss won the race.
fn insert_and_collect(
    bucket: &Mutex<Shard>,
    key: Key,
    decoded: &Arc<Vec<u8>>,
    limit: usize,
    retired: &mut Vec<Arc<Vec<u8>>>,
) {
    debug_assert!(retired.is_empty());
    let _ = retired.try_reserve_exact(MAX_ENTRIES);
    let mut shard = bucket.lock().unwrap_or_else(|e| e.into_inner());
    // (A miss that began before the PC ran short can end after the sweep, which
    // takes each shard's lock.)
    if !SHORT_OF_MEMORY.load(Relaxed) {
        shard.insert(key, decoded.clone(), limit, retired);
    }
}

/// The PC is short of memory: nothing is kept.
static SHORT_OF_MEMORY: AtomicBool = AtomicBool::new(false);

/// Once a second, on the thread that gives memory back: what is kept goes as the
/// PC runs short, and the cache fills again once it does not. Requests under way
/// have bytes of their own.
fn relieve(short: bool) {
    if SHORT_OF_MEMORY.swap(short, Relaxed) != short && short {
        release_decoded();
    }
}

fn allocate_output(
    request: &Request,
    mut reserve: impl FnMut(&mut Vec<u8>, usize) -> Result<(), std::collections::TryReserveError>,
    release: impl FnOnce(),
) -> Result<Vec<u8>, HRESULT> {
    let size = request.destination_size as usize;
    let mut data = Vec::new();
    if reserve(&mut data, size).is_err() {
        release();
        reserve(&mut data, size).map_err(|_| {
            super::fail(request, super::E_OUTOFMEMORY, "allocating zlib output")
        })?;
    }
    Ok(data)
}

/// A libdeflate decompressor of our own: the crate's takes initialised output
/// only.
struct Decoder(std::ptr::NonNull<libdeflate_sys::libdeflate_decompressor>);

impl Decoder {
    fn new() -> Option<Self> {
        // SAFETY: a plain allocation, null on failure.
        std::ptr::NonNull::new(unsafe { libdeflate_sys::libdeflate_alloc_decompressor() }).map(Self)
    }

    /// Inflates the zlib stream in `input` into `out`: the bytes written,
    /// which alone are initialised and verified; `None` refused, with part of
    /// `out` maybe written.
    fn zlib(&mut self, input: &[u8], out: &mut [std::mem::MaybeUninit<u8>]) -> Option<usize> {
        let mut written = 0;
        // SAFETY: a live decompressor, readable input and exclusive writable
        // output of the sizes passed; libdeflate reads nothing of the output
        // it has not written.
        let result = unsafe {
            libdeflate_sys::libdeflate_zlib_decompress(
                self.0.as_ptr(),
                input.as_ptr().cast(),
                input.len(),
                out.as_mut_ptr().cast(),
                out.len(),
                &mut written,
            )
        };
        (result == libdeflate_sys::libdeflate_result_LIBDEFLATE_SUCCESS && written <= out.len()).then_some(written)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: ours, and not used again.
        unsafe { libdeflate_sys::libdeflate_free_decompressor(self.0.as_ptr()) };
    }
}

fn inflate_uninit(source: &[u8], data: &mut Vec<u8>, size: usize) -> Result<(), HRESULT> {
    let _zone = leonida_tracy::zone!("dstorage: inflate");
    super::stats::timed(super::Phase::Inflate, || {
        debug_assert!(data.is_empty());
        thread_local! {
            static DECODER: RefCell<Option<Decoder>> = const { RefCell::new(None) };
        }
        if super::libdeflate_on() {
            let written = DECODER.with_borrow_mut(|slot| {
                if slot.is_none() {
                    *slot = Decoder::new();
                }
                slot.as_mut()?.zlib(source, &mut data.spare_capacity_mut()[..size])
            });
            if let Some(written) = written {
                // SAFETY: libdeflate verified the stream and initialised this
                // part of the reserved memory. The rest is never shown.
                unsafe { data.set_len(written) };
                return Ok(());
            }
        }
        // zlib-rs asks for initialised memory. It also takes what libdeflate
        // refused, as everywhere else.
        data.resize(size, 0);
        let result = super::inflate_zlib(source, data);
        data.truncate(result.unwrap_or(0));
        result.map(|_| ()).map_err(|_| super::INVALID_DATA)
    })
}

fn budget_mb(ram: Option<u64>) -> usize {
    match ram {
        Some(48..) => 512,
        Some(24..) => 256,
        Some(15..) => 128,
        _ => 0,
    }
}

/// The most the cache may be asked to hold.
const MOST_MB: usize = 1024;

fn asked_mb(value: Option<&str>, ram_gib: impl FnOnce() -> Option<u64>) -> usize {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) if !v.eq_ignore_ascii_case("auto") => v.parse::<usize>().unwrap_or(0).min(MOST_MB),
        _ => budget_mb(ram_gib()),
    }
}

/// `LEONIDA_DSTORAGE_RETRY`, read once.
pub(super) fn retries() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(test)
        || *ON.get_or_init(|| {
            let on = leonida_core::switch::on_by_default("LEONIDA_DSTORAGE_RETRY");
            if on {
                tracing::info!("dstorage: failed plain reads are tried once more (LEONIDA_DSTORAGE_RETRY)");
            }
            on
        })
}

fn budget() -> usize {
    #[cfg(test)]
    if let Some(limit) = tests::LIMIT.get() {
        return limit;
    }
    static BYTES: OnceLock<usize> = OnceLock::new();
    *BYTES.get_or_init(|| {
        let mb = asked_mb(std::env::var("LEONIDA_INFLATE_CACHE_MB").ok().as_deref(), super::total_ram_gib);
        if mb != 0 {
            tracing::info!(mb, "dstorage: decoded zlib requests kept in memory (LEONIDA_INFLATE_CACHE_MB)");
            leonida_gpu::on_ram_relief(relieve);
        }
        mb * MIB / SHARDS
    })
}

static CACHE: OnceLock<[Mutex<Shard>; SHARDS]> = OnceLock::new();

/// Give back disposable decoded blocks under resource pressure. In-flight
/// copies own their Arcs. Drop each shard outside its lock, before the next.
#[cold]
pub(super) fn release_decoded() {
    if let Some(shards) = CACHE.get() {
        for shard in shards {
            let mut guard = shard.lock().unwrap_or_else(|e| e.into_inner());
            let old = std::mem::take(&mut *guard);
            drop(guard);
            drop(old);
        }
    }
}

fn shard(key: &Key) -> &'static Mutex<Shard> {
    let shards = CACHE.get_or_init(|| std::array::from_fn(|_| Mutex::default()));
    let seed = match key.source {
        Source::File {
            generation, offset, ..
        } => offset ^ generation.wrapping_mul(0x9e3779b97f4a7c15),
        Source::Memory(bytes) => u64::from_le_bytes(bytes[..8].try_into().unwrap()),
    };
    &shards[(seed.wrapping_mul(0x9e3779b97f4a7c15) >> 60) as usize]
}

/// An INFO line at the first lookup, then each power of two from 1,024 on.
fn count(hit: bool, size: usize, memory: bool) {
    static REQUESTS: AtomicU64 = AtomicU64::new(0);
    static MEMORY: AtomicU64 = AtomicU64::new(0);
    static HITS: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    if hit {
        HITS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size as u64, Relaxed);
    }
    if memory {
        MEMORY.fetch_add(1, Relaxed);
    }
    let requests = REQUESTS.fetch_add(1, Relaxed) + 1;
    if requests == 1 || requests >= 1024 && requests.is_power_of_two() {
        tracing::info!(
            requests,
            from_memory = MEMORY.load(Relaxed),
            served = HITS.load(Relaxed),
            served_mb = BYTES.load(Relaxed) >> 20,
            "dstorage: zlib requests kept in memory so far (LEONIDA_INFLATE_CACHE_MB)"
        );
    }
}

pub(super) enum Entry<'a> {
    Decoded(Arc<Vec<u8>>),
    Uncached(Scratch),
    Replay(SourceBytes<'a>),
}

impl Entry<'_> {
    pub(super) fn fill(self, request: &Request, out: &mut [u8]) -> Result<usize, HRESULT> {
        let bytes: &[u8] = match &self {
            Self::Decoded(bytes) => bytes,
            Self::Uncached(bytes) => bytes,
            Self::Replay(source) => {
                // A changed reread can succeed with a shorter stream. Replay
                // only on final failure, or the bad stream can taint the tail
                // of a successful request. Recovery copies only verified bytes.
                return recover(request, source, out).or_else(|why| {
                    super::inflate(source, out).map_err(|hr| {
                        super::fail(request, hr, &format!("zlib ({why})"))
                    })
                });
            }
        };
        out[..bytes.len()].copy_from_slice(bytes);
        Ok(bytes.len())
    }
}

pub(super) enum Lookup {
    Hit(Arc<Vec<u8>>),
    Miss(Miss),
    Direct,
}

// None still needs private scratch for replay, but won't populate the cache.
pub(super) struct Miss(Option<(Key, usize)>);

/// File reads are stable for the life of the open, read-only, FILE_SHARE_READ
/// handle. A new open always receives a fresh generation, even at the same
/// path and object address. Memory sources can be overwritten between reads.
pub(super) fn lookup(request: &Request) -> Lookup {
    lookup_with_limit(request, if SHORT_OF_MEMORY.load(Relaxed) { 0 } else { budget() })
}

fn lookup_with_limit(request: &Request, limit: usize) -> Lookup {
    if request.options != ZLIB && request.options != (ZLIB | MEMORY_SOURCE) {
        return Lookup::Direct;
    }
    let size = request.destination_size;
    if size as usize > MAX_RECORD_BYTES || request.source_size == 0 || request.source.is_null() {
        return Lookup::Direct;
    }
    if limit == 0 && !retries() {
        return Lookup::Direct;
    }
    if size < 4096 || size as usize > limit {
        return Lookup::Miss(Miss(None));
    }
    let memory = request.options & MEMORY_SOURCE != 0;
    let source = if memory {
        // SAFETY: request validation and lifetime are the same as read_source.
        let bytes = unsafe {
            std::slice::from_raw_parts(request.source.cast::<u8>(), request.source_size as usize)
        };
        Source::Memory(*blake3::hash(bytes).as_bytes())
    } else {
        // SAFETY: file reference is held by this worker until completion.
        let file = unsafe { &*request.source.cast::<super::Instance<super::File>>() };
        Source::File {
            generation: file.state.generation,
            offset: request.offset,
            bytes: request.source_size,
        }
    };
    let key = Key { source, size };
    let bucket = shard(&key);
    let hit = bucket.lock().unwrap_or_else(|e| e.into_inner()).get(&key);
    count(hit.is_some(), size as usize, memory);
    match hit {
        Some(data) => Lookup::Hit(data),
        None => Lookup::Miss(Miss(Some((key, limit)))),
    }
}

impl Miss {
    /// Promote a verified disk hit using the same key, admission limits and
    /// retirement path as a fresh inflate. A failed copy is just a cache miss.
    pub(super) fn remember_stored(self, bytes: &[u8]) {
        let Some((key, limit)) = self.0 else { return };
        let size = key.size as usize;
        let mut data = Vec::new();
        if bytes.len() > size || data.try_reserve_exact(size).is_err() {
            return;
        }
        data.extend_from_slice(bytes);
        Self::remember(key, limit, data);
    }

    // No lock held during I/O, decoding or copying to the title. Cache only
    // successful results, and never remember uninitialised destination tails.
    pub(super) fn serve<'a>(self, request: &Request, compressed: SourceBytes<'a>) -> Result<Entry<'a>, HRESULT> {
        let size = request.destination_size as usize;
        let Some((key, limit)) = self.0 else {
            // Keep retryable decodes private even with the cache disabled. A
            // decoder can write past its returned prefix on padded input.
            let mut data = Scratch::intermediate(size).map_err(|_| {
                super::fail(request, super::E_OUTOFMEMORY, "allocating zlib output")
            })?;
            let Ok(n) = super::inflate(&compressed, &mut data) else {
                return Ok(Entry::Replay(compressed));
            };
            data.truncate(n);
            return Ok(Entry::Uncached(data));
        };
        let mut data = allocate_output(request, Vec::try_reserve_exact, super::release_caches)?;
        // #820/#827: a decoder may have written part of a block when it
        // fails, with no reliable byte count. Keep the same source alive
        // through recovery and any final replay inside into_destination.
        if inflate_uninit(&compressed, &mut data, size).is_err() {
            return Ok(Entry::Replay(compressed));
        }

        Ok(Entry::Decoded(Self::remember(key, limit, data)))
    }

    fn remember(key: Key, limit: usize, data: Vec<u8>) -> Arc<Vec<u8>> {
        let decoded = Arc::new(data);
        RETIRED.with_borrow_mut(|retired| {
            insert_and_collect(shard(&key), key, &decoded, limit, retired);
            retired.clear();
        });
        decoded
    }
}

/// `LEONIDA_DSTORAGE_RETRY_UNCACHED` (on; `0`: off), read once: the record of
/// a failed decode is read again past the system's file cache
/// ([`read_uncached`]), so a bad cached page is not read a second time.
fn uncached_retry() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(test) || *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_DSTORAGE_RETRY_UNCACHED"))
}

/// The record at `offset` read again into `out` past the system's file cache: the
/// file opened anew from `file` (`ReOpenFile` with `FILE_FLAG_NO_BUFFERING`), the read
/// widened to whole 4 KiB sectors at an aligned offset into an aligned buffer, and only
/// a read that covers the whole record copied into `out`. `None` (nothing written to
/// `out`) where any of that is refused: a volume that wants other sectors, a record
/// past [`MAX_RETRY_BYTES`], a short read.
#[cold]
fn read_uncached(file: &std::fs::File, out: &mut [u8], offset: u64) -> Option<()> {
    use std::os::windows::fs::FileExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_SHARE_READ, ReOpenFile};

    const SECTOR: usize = 4096;
    if out.is_empty() || out.len() > MAX_RETRY_BYTES {
        return None;
    }
    let (start, skip, span) = sector_span(offset, out.len(), SECTOR)?;
    // SAFETY: `file` is a live handle for the whole call; the new one is ours.
    let handle = unsafe { ReOpenFile(file.as_raw_handle(), GENERIC_READ, FILE_SHARE_READ, FILE_FLAG_NO_BUFFERING) };
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: a handle `ReOpenFile` just returned, owned by this `File` alone.
    let direct = unsafe { std::fs::File::from_raw_handle(handle) };
    let mut bytes = Vec::<u8>::new();
    bytes.try_reserve_exact(span + SECTOR - 1).ok()?;
    bytes.resize(span + SECTOR - 1, 0);
    let pad = bytes.as_ptr().align_offset(SECTOR);
    let aligned = bytes.get_mut(pad..pad + span)?;
    // (the end of the file may cut the last sector short, never the record)
    if super::shield::waits(|| direct.seek_read(aligned, start)).ok()? < skip + out.len() {
        return None;
    }
    out.copy_from_slice(&aligned[skip..skip + out.len()]);
    Some(())
}

/// For `len` bytes at `offset`, read in whole sectors of `sector` bytes: the aligned
/// start, the bytes to skip there, and the whole sectors' length. `None` on overflow
/// or past `i64::MAX`.
fn sector_span(offset: u64, len: usize, sector: usize) -> Option<(u64, usize, usize)> {
    let skip = (offset % sector as u64) as usize;
    let start = offset - skip as u64;
    let span = skip.checked_add(len)?.checked_next_multiple_of(sector)?;
    (start.checked_add(span as u64)? <= i64::MAX as u64).then_some((start, skip, span))
}

/// A failed plain read's record read again: past the file cache first
/// ([`uncached_retry`]), else as any read.
#[cold]
fn read_again(file: &std::fs::File, out: &mut [u8], offset: u64) -> Result<(), (usize, HRESULT)> {
    if uncached_retry() && read_uncached(file, out, offset).is_some() {
        return Ok(());
    }
    super::read_exact_at(file, out, offset)
}

/// Failed plain file reads only. Use the original file for the retry,
/// independently of the decoded cache. Never extend a borrowed memory span.
#[cold]
pub(super) fn recover(request: &Request, source: &[u8], out: &mut [u8]) -> Result<usize, &'static str> {
    if !retries() {
        return Err("not tried again");
    }
    if request.options != ZLIB {
        return Err("no archive retry for a memory source");
    }
    let file = request.file_source().ok_or("no file for archive retry")?;
    // SAFETY: queued file requests keep the original file alive until completion.
    let entry = unsafe { &(*file).state };
    retry_archive(
        source,
        out,
        entry.id.as_ref().and_then(super::store::FileId::basename),
        request.offset,
        entry.length.or_else(|| entry.file.metadata().ok().map(|m| m.len())),
        |buf, at| read_again(&entry.file, buf, at),
    )
}

// A trailer read or size check can fail after the first decode error.
// Only a terminal decoder error can diagnose the record's contents.
#[derive(Debug, PartialEq, Eq)]
enum RetryError {
    Decode(&'static str),
    Other(&'static str),
}

impl From<&'static str> for RetryError {
    fn from(why: &'static str) -> Self {
        Self::Other(why)
    }
}

impl RetryError {
    fn reason(&self) -> &'static str {
        match *self {
            Self::Decode(why) | Self::Other(why) => why,
        }
    }
}

/// How many bytes past its declared end a record of an archive that does not
/// decode is read again with. The title's own 64 KiB records may leave out the
/// end of the stream's four-byte checksum. A smaller page of an archive made
/// by a mod's tools can be declared a few bytes shorter than its stream (one
/// of 2,400 bytes declared at 418 that needs 423), and its request failed.
/// The stream says itself where it ends and is checked, so what is read past
/// it does nothing.
fn past_end(output: usize) -> u64 {
    match output {
        0x1_0000 => 4,
        1..=0x10_0000 => 4096,
        _ => 0,
    }
}

fn finish_record(source: &mut Vec<u8>, out: &mut [u8], tail: &[u8]) -> Result<usize, RetryError> {
    if source.len() > MAX_RETRY_BYTES - tail.len() {
        return Err(RetryError::Other("record size outside archive retry limits"));
    }
    // A normal Vec growth here can double the buffer for just four bytes.
    source.try_reserve_exact(tail.len()).map_err(|_| "no memory for retry")?;
    source.extend_from_slice(tail);
    let n = super::inflate_zlib(source, out).map_err(RetryError::Decode)?;
    if n != out.len() {
        return Err(RetryError::Other("completed record did not fill destination"));
    }
    Ok(n)
}

// #820: distinguish transient reads from a reproducibly invalid stream.
// Bypass the pool of reopened handles. Only a complete, checksum-verified
// zlib stream can turn a failed request into a successful one.
#[cold]
fn retry_archive(
    source: &[u8],
    output: &mut [u8],
    archive: Option<&str>,
    offset: u64,
    length: Option<u64>,
    mut read: impl FnMut(&mut [u8], u64) -> Result<(), (usize, HRESULT)>,
) -> Result<usize, &'static str> {
    // Uncached requests can have much larger destinations. Bound both
    // scratch buffers before rereading, even for a tiny compressed record.
    if source.is_empty() || source.len() > MAX_RETRY_BYTES || output.len() > MAX_RETRY_BYTES {
        return Err("record size outside archive retry limits");
    }
    let mut fresh = Vec::new();
    fresh.try_reserve_exact(source.len()).map_err(|_| "no memory for retry")?;
    fresh.resize(source.len(), 0);
    // An I/O error can itself be ERROR_INVALID_DATA. Never interpret it as
    // a decoder failure or try adding a trailer to a partially read buffer.
    let mut read_part = |buf: &mut [u8], at, part| {
        read(buf, at).map_err(|(done, hr)| {
            tracing::warn!(
                archive, offset, part, at, requested = buf.len(), read = done,
                retry_hr = format_args!("{:#010x}", hr as u32),
                "dstorage: archive retry read failed"
            );
            "archive retry read failed"
        })
    };
    read_part(&mut fresh, offset, "record")?;
    let read_len = fresh.len();
    let digest = blake3::hash(&fresh);
    let changed = source != fresh;
    // Leave the first decoder's partial writes intact if either retry fails.
    let mut decoded = Vec::new();
    decoded.try_reserve_exact(output.len()).map_err(|_| "no memory for retry")?;
    decoded.resize(output.len(), 0);
    let mut trailer_read = 0;
    let result = super::inflate_zlib(&fresh, &mut decoded).or_else(|why| {
        // #827: a record of an archive may omit the end of its stream
        // from source_size ([`past_end`]). Never read beyond EOF.
        let past = past_end(output.len());
        if past == 0 || !archive.is_some_and(|name| name.ends_with(".rpf")) {
            return Err(RetryError::Decode(why));
        }
        let at = offset.checked_add(source.len() as u64).ok_or("record offset overflow")?;
        let available = length.ok_or("archive length unknown")?.saturating_sub(at);
        let tail = available.min(past) as usize;
        if tail == 0 {
            return Err(RetryError::Decode(why));
        }
        let mut extra = [0; 4096];
        read_part(&mut extra[..tail], at, "trailer")?;
        trailer_read = tail;
        finish_record(&mut fresh, &mut decoded, &extra[..tail])
    });
    tracing::warn!(
        archive, offset, requested = source.len(), read = read_len, trailer_read,
        digest = %digest, changed, written = result.as_ref().ok().copied(),
        recovered = result.is_ok(), reason = result.as_ref().err().map(RetryError::reason),
        "dstorage: retried archive read with zlib-rs"
    );
    let n = result.map_err(|error| match error {
        RetryError::Decode(_) if !changed && source.iter().all(|&byte| byte == 0) => {
            "archive record was all zeros on both reads"
        }
        _ => error.reason(),
    })?;
    output[..n].copy_from_slice(&decoded[..n]);
    Ok(n)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{
        Destination, FILE_VTABLE, File, INVALID_DATA, Instance, Object, execute, store,
    };
    use super::*;
    use std::cell::Cell;

    /// [`sector_span`]: whole sectors around the record, the start aligned
    /// down and the end up, and no span that overflows.
    #[test]
    fn a_record_is_read_in_the_whole_sectors_around_it() {
        assert_eq!(sector_span(0, 1, 4096), Some((0, 0, 4096)));
        assert_eq!(sector_span(4093, 3, 4096), Some((0, 4093, 4096)));
        assert_eq!(sector_span(4093, 4, 4096), Some((0, 4093, 8192)));
        assert_eq!(sector_span(4096, 4096, 4096), Some((4096, 0, 4096)));
        assert_eq!(sector_span(8197, 10, 512), Some((8192, 5, 512)));
        assert_eq!(sector_span(i64::MAX as u64, 2, 4096), None);
        assert_eq!(sector_span(0, usize::MAX, 4096), None);
    }

    /// [`read_uncached`] gives the record's bytes wherever it starts, the
    /// end of the file cutting its last sector short; a record past the
    /// end, an empty one or one past [`MAX_RETRY_BYTES`] gives nothing and
    /// leaves `out` as it was. A volume that refuses unbuffered reads at
    /// these sizes gives nothing for every record (then the plain read is
    /// tried), which the test allows.
    #[test]
    fn a_record_read_past_the_cache_is_the_files_bytes() {
        let path = std::env::temp_dir().join(format!("leonida-uncached-{}.rpf", std::process::id()));
        let bytes: Vec<u8> = (0..9000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let direct = {
            let mut out = [0u8; 16];
            read_uncached(&file, &mut out, 0).is_some()
        };
        for (at, len) in [(0usize, 1usize), (4093, 7), (4096, 4096), (8990, 10), (1, 8999)] {
            let mut out = vec![0xA5; len];
            match read_uncached(&file, &mut out, at as u64) {
                Some(()) => assert_eq!(out, bytes[at..at + len], "{at}+{len}"),
                None => {
                    assert!(!direct, "{at}+{len} refused where the volume reads past the cache");
                    assert!(out.iter().all(|&b| b == 0xA5));
                }
            }
        }
        for (at, len) in [(8995usize, 10usize), (9000, 1), (0, 0)] {
            let mut out = vec![0xA5; len];
            assert!(read_uncached(&file, &mut out, at as u64).is_none(), "{at}+{len}");
            assert!(out.iter().all(|&b| b == 0xA5));
        }
        let mut big = vec![0u8; MAX_RETRY_BYTES + 1];
        assert!(read_uncached(&file, &mut big, 0).is_none());
        drop(file);
        let _ = std::fs::remove_file(&path);
    }

    thread_local! {
        pub(in super::super) static NOTIFIED: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
        pub(in super::super) static LIMIT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    fn compressed(len: usize) -> Vec<u8> {
        let mut output = vec![0; zlib_rs::compress_bound(len)];
        let (stream, code) =
            zlib_rs::compress_slice(&mut output, &vec![0x33; len], Default::default());
        assert_eq!(code, zlib_rs::ReturnCode::Ok);
        stream.to_vec()
    }

    // Compare the actual request dispatcher with the cache disabled, on a
    // miss, and on a second request. Observe the post-fill GPU notification
    // on this worker, including when the decoder reports an error.
    fn compare(
        request: Request,
        key: Key,
        expected: Result<(), HRESULT>,
        cacheable: bool,
    ) -> Vec<u8> {
        let mut baseline = Vec::new();
        let size = request.destination_size as usize;
        for limit in [0, MIB, MIB] {
            let mut out = vec![0xa5; size];
            let request = Request {
                destination: out.as_mut_ptr().cast(),
                ..request
            };
            NOTIFIED.set(None);
            LIMIT.set(Some(limit));
            let result = execute(&request, Some(&Destination::Title), None).map(drop);
            LIMIT.set(None);
            assert_eq!(result, expected, "{key:?} limit={limit}");
            assert_eq!(NOTIFIED.take(), Some((request.destination as usize, size)));
            if limit == 0 {
                baseline = out;
            } else {
                assert!(out == baseline, "cached output differed from direct output");
                assert_eq!(
                    shard(&key).lock().unwrap().data.contains_key(&key),
                    cacheable
                );
            }
        }
        baseline
    }

    fn memory_request(source: &[u8], size: usize) -> (Request, Key) {
        let request = Request {
            options: ZLIB | MEMORY_SOURCE,
            source: source.as_ptr().cast(),
            offset: 0,
            source_size: source.len() as u32,
            destination_size: size as u32,
            intermediate_size: 0,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        let key = Key {
            source: Source::Memory(*blake3::hash(source).as_bytes()),
            size: size as u32,
        };
        (request, key)
    }

    fn archive(
        source: &[u8],
        missing: usize,
        size: usize,
        expected: Result<(), HRESULT>,
    ) -> Vec<u8> {
        archive_with_first_read(source, missing, size, expected, None)
    }

    fn archive_with_first_read(
        source: &[u8],
        missing: usize,
        size: usize,
        expected: Result<(), HRESULT>,
        first_read: Option<&[u8]>,
    ) -> Vec<u8> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Relaxed);
        let path = std::env::temp_dir().join(format!("leonida-zlib-{}-{id}.rpf", std::process::id()));
        std::fs::write(&path, source).unwrap();
        let handle = std::fs::File::open(&path).unwrap();
        let id = store::FileId::of(path.to_str().unwrap(), &handle);
        let file = Instance {
            base: Object::new("dstorage file", &FILE_VTABLE),
            refs: std::sync::atomic::AtomicU32::new(1),
            state: File::new(handle, Some(false), id),
        };
        // Feed the pooled reader a different record. Recovery always reads
        // the original file, so no file needs to change while open.
        let alternate = path.with_extension("first");
        if let Some(bytes) = first_read {
            assert_eq!(bytes.len(), source.len());
            std::fs::write(&alternate, bytes).unwrap();
            let reader = std::fs::File::open(&alternate).unwrap();
            file.state.readers.lock().unwrap().push(reader);
        }
        let (mut request, mut key) = memory_request(source, size);
        request.source = std::ptr::from_ref(&file).cast();
        request.options = ZLIB;
        request.source_size -= missing as u32;
        key.source = Source::File {
            generation: file.state.generation,
            offset: 0,
            bytes: request.source_size,
        };
        let cacheable = expected.is_ok() && missing == 0 && first_read.is_none();
        let out = compare(request, key, expected, cacheable);
        drop(file);
        if first_read.is_some() {
            std::fs::remove_file(alternate).unwrap();
        }
        std::fs::remove_file(path).unwrap();
        out
    }

    #[test]
    fn shorter_verified_reread_cannot_publish_the_failed_decoders_tail() {
        let mut bad = compressed(8192);
        *bad.last_mut().unwrap() ^= 1;
        let mut good = compressed(4096);
        assert!(good.len() <= bad.len());
        good.resize(bad.len(), 0);

        // Prove the original decoder writes past the end of the good stream.
        let mut partial = vec![0xa5; 8192];
        assert_eq!(super::super::inflate(&bad, &mut partial), Err(INVALID_DATA));
        assert_eq!(partial[4096], 0x33);
        Scratch::intermediate(8192).unwrap().fill(0xcc);
        let out = archive_with_first_read(&good, 0, 8192, Ok(()), Some(&bad));
        assert_eq!(&out[..4096], &[0x33; 4096]);
        assert_eq!(&out[4096..], &[0xa5; 4096]);
    }

    #[test]
    fn padded_short_stream_publishes_only_the_returned_prefix() {
        // A fixed-Huffman 'A' followed by enough input padding to exercise
        // libdeflate's fast loop, which stores two bytes for one literal.
        let mut stream = vec![0x78, 0x9c, 0x73, 0x04, 0, 0, 0x42, 0, 0x42];
        stream.extend_from_slice(&[0; 64]);
        let (request, key) = memory_request(&stream, 4096);
        let out = compare(request, key, Ok(()), true);
        assert_eq!(out[0], b'A');
        assert!(out[1..].iter().all(|&byte| byte == 0xa5));
    }

    #[test]
    fn zlib_before_bcpack_exposes_only_the_inflated_bytes_on_reuse() {
        let mut retained = super::super::Scratch::intermediate(16384).unwrap();
        retained.fill(0xa5);
        let at = retained.as_ptr();
        drop(retained);
        let compressed = compressed(4096);
        let (mut request, _) = memory_request(&compressed, 8192);
        request.options |= 1 << 1;
        request.intermediate_size = 8192;
        let packed = super::super::unpacked_source(&request, 1, None).unwrap();
        assert_eq!(packed.as_ptr(), at);
        assert_eq!(&*packed, &[0x33; 4096]);
    }

    #[test]
    fn damaged_streams_preserve_partial_writes_error_and_untouched_tail() {
        for (size, payload) in [(65536, 65536), (393216, 393216), (393216, 393216 - 4096)] {
            let mut source = compressed(payload);
            *source.last_mut().unwrap() ^= 1;
            let out = archive(&source, 0, size, Err(INVALID_DATA));
            assert!(out[..payload].iter().all(|&b| b == 0x33));
            assert!(out[payload..].iter().rev().take(64).all(|&b| b == 0xa5));
            let (request, key) = memory_request(&source, size);
            let out = compare(request, key, Err(INVALID_DATA), false);
            assert!(out[..payload].iter().all(|&b| b == 0x33));
        }
        let (request, key) = memory_request(b"not a zlib stream", 65536);
        assert!(
            compare(request, key, Err(INVALID_DATA), false)
                .iter()
                .all(|&b| b == 0xa5)
        );
    }

    #[test]
    fn complete_short_and_truncated_records_use_the_same_destination_contract() {
        let full = compressed(65536);
        for missing in 0..=4 {
            let out = archive(&full, missing, 65536, Ok(()));
            assert!(out.iter().all(|&b| b == 0x33));
        }
        archive(&full, 5, 65536, Err(INVALID_DATA));
        archive(&full, 1, 131072, Err(INVALID_DATA));
        let (request, key) = memory_request(&full[..full.len() - 1], 65536);
        compare(request, key, Err(INVALID_DATA), false);
        // Uncacheable output sizes must continue through the ordinary path.
        let (request, key) = memory_request(&full, 4 * MIB + 1);
        let out = compare(request, key, Ok(()), false);
        assert_eq!(out[65536], 0xa5);
        let short = compressed(61440);
        let out = archive(&short, 0, 65536, Ok(()));
        assert!(out[..61440].iter().all(|&b| b == 0x33));
        assert!(out[61440..].iter().all(|&b| b == 0xa5));
    }

    fn key(i: u64) -> Key {
        Key {
            source: Source::File {
                generation: i,
                offset: 0,
                bytes: 4,
            },
            size: 8,
        }
    }

    #[test]
    fn stored_result_respects_ram_admission_and_keeps_only_the_verified_prefix() {
        let key = Key { size: 16384, ..key(u64::MAX) };
        let cached = || shard(&key).lock().unwrap().get(&key);
        let payload = vec![0x31; key.size as usize - 7];
        Miss(None).remember_stored(&payload);
        assert!(cached().is_none());
        Miss(Some((key, MIB))).remember_stored(&vec![0; key.size as usize + 1]);
        assert!(cached().is_none());
        Miss(Some((key, MIB))).remember_stored(&payload);
        let hit = cached().expect("disk hit retained for the next read");
        assert_eq!(hit.as_slice(), payload);
        assert_eq!(hit.capacity(), key.size as usize);
    }

    #[test]
    fn only_verified_bytes_become_visible_in_reserved_output() {
        let mut input = compressed(4096);
        let mut data = Vec::with_capacity(8192);
        *input.last_mut().unwrap() ^= 1;
        assert_eq!(inflate_uninit(&input, &mut data, 8192), Err(INVALID_DATA));
        assert!(data.is_empty());
        *input.last_mut().unwrap() ^= 1;
        inflate_uninit(&input, &mut data, 8192).unwrap();
        assert_eq!(data, [0x33; 4096]);
    }

    #[test]
    fn allocation_releases_once_and_retries_once_or_returns_oom() {
        let (request, _) = memory_request(b"test", 4096);
        for fail_again in [false, true] {
            let mut attempts = 0;
            let releases = std::cell::Cell::new(0);
            let result = allocate_output(&request, |data, size| {
                assert_eq!(releases.get(), attempts);
                attempts += 1;
                let fail = attempts == 1 || fail_again;
                data.try_reserve_exact(if fail { usize::MAX } else { size })
            }, || releases.set(releases.get() + 1));
            assert_eq!((attempts, releases.get()), (2, 1));
            if fail_again {
                assert_eq!(result.unwrap_err(), super::super::E_OUTOFMEMORY);
            } else {
                let data = result.unwrap();
                assert!(data.is_empty() && data.capacity() >= 4096);
            }
        }
        let data = allocate_output(&request, Vec::try_reserve_exact, || panic!("unneeded release")).unwrap();
        assert!(data.is_empty() && data.capacity() >= 4096);
    }

    #[test]
    fn full_referenced_sweep_releases_last_arcs_after_unlock_and_charges_capacity() {
        let bucket = Mutex::new(Shard::default());
        let mut retired = Vec::new();
        let mut weak = Vec::new();
        let budget = MAX_ENTRIES * 8;
        for i in 0..MAX_ENTRIES as u64 {
            let value = Arc::new(vec![3; 8]);
            weak.push(Arc::downgrade(&value));
            insert_and_collect(&bucket, key(i), &value, budget, &mut retired);
            bucket.lock().unwrap().get(&key(i)).unwrap();
        }
        let active = weak[1].upgrade().unwrap();
        let mut bytes = Vec::with_capacity(budget);
        bytes.push(7);
        let decoded = Arc::new(bytes);
        insert_and_collect(&bucket, key(9000), &decoded, budget, &mut retired);
        assert_eq!(retired.len(), MAX_ENTRIES);
        assert_eq!(Arc::strong_count(&retired[0]), 1);
        assert!(weak.iter().all(|w| w.upgrade().is_some()));
        {
            let shard = bucket.try_lock().expect("shard unlocked before releasing evictions");
            assert_eq!((shard.used, shard.order.len(), shard.data.len()), (budget, 1, 1));
        }
        retired.clear();
        assert!(weak[0].upgrade().is_none());
        assert_eq!(Arc::strong_count(&active), 1);
        assert_eq!(active.as_slice(), &[3; 8]);
        drop(active);
        assert!(weak.iter().all(|w| w.upgrade().is_none()));
        // A duplicate cannot evict the winner, even with a full budget.
        insert_and_collect(&bucket, key(9000), &Arc::new(vec![9; 8]), budget, &mut retired);
        assert!(retired.is_empty());
        assert!(Arc::ptr_eq(&bucket.lock().unwrap().get(&key(9000)).unwrap(), &decoded));
    }

    #[test]
    fn racing_decodes_publish_only_one_value() {
        let bucket = Mutex::new(Shard::default());
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for i in 0..4 {
                let (bucket, start) = (&bucket, &start);
                scope.spawn(move || {
                    let value = Arc::new(vec![i; 8]);
                    start.wait();
                    insert_and_collect(bucket, key(0), &value, 8, &mut Vec::new());
                    assert_eq!(value.as_slice(), &[i; 8]);
                });
            }
        });
        let shard = bucket.lock().unwrap();
        assert_eq!((shard.used, shard.order.len(), shard.data.len()), (8, 1, 1));
    }

    #[test]
    fn pressure_releases_cache_ownership_but_keeps_active_copies() {
        // Clearing the process-wide cache must not race the cache hit tests.
        const CHILD: &str = "LEONIDA_TEST_DSTORAGE_PRESSURE";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let bucket = shard(&key(0));
        let mut cache = bucket.lock().unwrap();
        cache.insert(key(0), Arc::new(vec![7; 8]), 16, &mut Vec::new());
        cache.insert(key(1), Arc::new(vec![9; 8]), 16, &mut Vec::new());
        let active = cache.get(&key(0)).unwrap();
        let idle = Arc::downgrade(&cache.get(&key(1)).unwrap());
        drop(cache);

        release_decoded();
        assert!(idle.upgrade().is_none());
        assert_eq!(Arc::strong_count(&active), 1);
        assert_eq!(active.as_slice(), &[7; 8]);
        let mut cache = bucket.lock().unwrap();
        assert_eq!((cache.used, cache.order.len(), cache.data.len()), (0, 0, 0));
        cache.insert(key(0), Arc::new(vec![3; 8]), 8, &mut Vec::new());
        assert_eq!(cache.get(&key(0)).unwrap().as_slice(), &[3; 8]);
        drop(cache);

        // The PC runs short of memory: what is kept goes, and a decode that
        // began before keeps nothing after.
        let kept = |i: u64| shard(&key(i)).lock().unwrap().data.contains_key(&key(i));
        relieve(true);
        assert!(!kept(0));
        let decoded = Arc::new(vec![5; 8]);
        insert_and_collect(shard(&key(2)), key(2), &decoded, 16, &mut Vec::new());
        assert!(!kept(2) && Arc::strong_count(&decoded) == 1);
        // It is over: the cache fills again.
        relieve(true);
        relieve(false);
        insert_and_collect(shard(&key(2)), key(2), &decoded, 16, &mut Vec::new());
        assert!(kept(2));
        relieve(false);
        assert!(kept(2), "nothing goes while there is memory");
    }

    #[test]
    fn a_full_second_chance_pass_preserves_order_and_resets_each_reference_once() {
        let mut cache = Shard::default();
        let mut retired = Vec::with_capacity(3);
        for i in 0..4 {
            cache.insert(key(i), Arc::new(vec![i as u8; 8]), 32, &mut retired);
        }
        for start in 0..2 {
            for i in start..start + 4 {
                cache.get(&key(i)).unwrap();
                cache.get(&key(i)).unwrap();
            }
            assert_eq!(cache.referenced, 4);
            cache.insert(key(start + 4), Arc::new(vec![4; 8]), 32, &mut retired);
            assert_eq!(retired.pop().unwrap()[0], start as u8);
            assert_eq!(cache.order.front(), Some(&key(start + 1)));
            assert_eq!(cache.referenced, 0);
            assert_eq!(cache.cold, start == 0);
        }
        cache.get(&key(2)).unwrap();
        cache.insert(key(6), Arc::new(vec![6; 8]), 32, &mut retired);
        assert_eq!(retired.pop().unwrap()[0], 3);
        assert_eq!(cache.referenced, 0);
        assert!(cache.get(&key(2)).is_some());
    }

    #[test]
    fn clock_keeps_hot_entries_and_active_copies_survive_eviction() {
        let mut cache = Shard::default();
        for i in 0..2 {
            cache.insert(key(i), Arc::new(vec![i as u8; 8]), 16, &mut Vec::new());
        }
        let hold = cache.get(&key(0)).unwrap();
        cache.insert(key(2), Arc::new(vec![2; 8]), 16, &mut Vec::new());
        assert!(cache.get(&key(1)).is_none());
        assert!(cache.get(&key(0)).is_some());
        for i in 3..9 {
            cache.insert(key(i), Arc::new(vec![i as u8; 8]), 16, &mut Vec::new());
        }
        assert_eq!(hold.as_slice(), &[0; 8]);
        assert_eq!(cache.used, 16);
    }
    #[test]
    fn concurrent_misses_cannot_double_charge_or_override_a_value() {
        let mut cache = Shard::default();
        for _ in 0..4 {
            cache.insert(key(1), Arc::new(vec![3; 8]), 8, &mut Vec::new());
        }
        assert_eq!((cache.used, cache.order.len()), (8, 1));
        assert!(cache.get(&key(2)).is_none());
        assert!(cache.get(&Key { size: 7, ..key(1) }).is_none());
        cache.insert(key(3), Arc::new(vec![0; 9]), 8, &mut Vec::new());
        assert!(cache.get(&key(1)).is_some());
        assert_eq!(budget_mb(Some(8)), 0);
        assert_eq!(asked_mb(None, || Some(32)), 256);
        assert_eq!(asked_mb(Some(""), || None), 0);
        assert_eq!(asked_mb(Some("0"), || unreachable!()), 0);
        assert_eq!(asked_mb(Some("off"), || unreachable!()), 0);
        assert_eq!(asked_mb(Some("many"), || unreachable!()), 0);
        assert_eq!(asked_mb(Some("99999"), || unreachable!()), MOST_MB);
        assert_eq!(asked_mb(Some(" auto "), || Some(32)), 256);
    }

    #[test]
    fn a_small_page_declared_short_is_completed_from_what_follows_it() {
        // 2,400 bytes that do not compress to nothing, and an archive that goes on after their stream.
        let page: Vec<u8> = (0..2400u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let mut stream = vec![0; zlib_rs::compress_bound(page.len())];
        let (stream, code) = zlib_rs::compress_slice(&mut stream, &page, Default::default());
        assert_eq!(code, zlib_rs::ReturnCode::Ok);
        let mut disk = vec![0x77; 40];
        disk.extend_from_slice(stream);
        disk.extend([0x5A; 9000]);
        let declared = &stream[..stream.len() - 5];
        let read = |archive: &str, declared: &[u8], length: usize| {
            let mut out = vec![0xa5; page.len()];
            let result = retry_archive(declared, &mut out, Some(archive), 40, Some(length as u64), |dest, at| {
                dest.copy_from_slice(&disk[at as usize..at as usize + dest.len()]);
                Ok(())
            });
            (result.is_ok(), out)
        };
        assert_eq!(read("mod.rpf", declared, disk.len()), (true, page.clone()));
        // The stream's last bytes alone behind it, and none of them.
        assert_eq!(read("mod.rpf", declared, 40 + stream.len()), (true, page.clone()));
        let untouched = vec![0xa5; page.len()];
        assert_eq!(read("mod.rpf", declared, 40 + declared.len()), (false, untouched.clone()));
        // Another kind of file, and a stream that is damaged.
        assert_eq!(read("mod.bin", declared, disk.len()), (false, untouched.clone()));
        let mut damaged = declared.to_vec();
        damaged[declared.len() / 2] ^= 0x10;
        let mut out = vec![0xa5; page.len()];
        let result = retry_archive(&damaged, &mut out, Some("mod.rpf"), 40, Some(disk.len() as u64), |dest, at| {
            let at = at as usize;
            dest.copy_from_slice(if at == 40 { &damaged[..] } else { &disk[at..at + dest.len()] });
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(out, untouched);
    }

    #[test]
    fn what_is_read_past_a_record_follows_its_size() {
        assert_eq!([0, 1, 2400, 0xFFFF, 0x1_0000, 0x1_0001, 0x10_0000, 0x10_0001].map(past_end), [0, 4096, 4096, 4096, 4, 4096, 4096, 0]);
    }

    #[test]
    fn short_archive_trailer_requires_checksum_and_exact_length() {
        // zlib-compressed 4096 x 'A'.
        let data = [
            120, 156, 237, 193, 1, 13, 0, 0, 0, 194, 160, 108, 239, 95, 202, 30, 14, 40, 0, 0, 0,
            160, 115, 3, 255, 173, 16, 61,
        ];
        for missing in 1..=5 {
            let (head, tail) = data.split_at(data.len() - missing);
            let mut out = vec![0; 4096];
            let result = finish_record(&mut head.to_vec(), &mut out, tail);
            // (How many bytes a caller passes is its own rule, [`past_end`].)
            assert_eq!(result.unwrap(), 4096);
            assert!(out.iter().all(|&b| b == b'A'));
            assert!(finish_record(&mut head.to_vec(), &mut out, &[0; 4]).is_err());
            assert!(finish_record(&mut head.to_vec(), &mut [0; 4097], tail).is_err());
        }
    }

    #[test]
    fn oversized_retry_is_skipped_before_rereading_or_writing() {
        let mut oversized = vec![0xa5; MAX_RETRY_BYTES + 1];
        let mut small = [0x33; 16];
        assert_eq!(
            retry_archive(&small, &mut oversized, None, 0, None, |_, _| panic!("unexpected reread")),
            Err("record size outside archive retry limits")
        );
        assert_eq!(
            retry_archive(&oversized, &mut small, None, 0, None, |_, _| panic!("unexpected reread")),
            Err("record size outside archive retry limits")
        );
        assert!(oversized.iter().all(|&b| b == 0xa5));
        assert_eq!(small, [0x33; 16]);

        oversized.truncate(MAX_RETRY_BYTES);
        assert_eq!(
            finish_record(&mut oversized, &mut small, &[0; 4]),
            Err(RetryError::Other("record size outside archive retry limits"))
        );
        assert_eq!(oversized.len(), MAX_RETRY_BYTES);
    }

    /// Damaged only in the copy the system kept: the drive's bytes are good, and the title has its record.
    #[test]
    fn a_record_too_long_for_the_cache_is_read_again_all_the_same() {
        const LONG: usize = 5_963_776;
        const { assert!(LONG > MAX_RECORD_BYTES) };
        let good = compressed(LONG);
        let mut damaged = good.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let mut out = vec![0; LONG];
        let read = |buf: &mut [u8], _| {
            buf.copy_from_slice(&good);
            Ok(())
        };
        assert_eq!(retry_archive(&damaged, &mut out, Some("levels.rpf"), 0, None, read), Ok(LONG));
        let mut whole = vec![0; LONG];
        super::super::inflate_zlib(&good, &mut whole).unwrap();
        assert!(out == whole);
    }

    #[test]
    fn file_retry_requires_a_complete_valid_stream() {
        let good = [
            120, 156, 237, 193, 1, 13, 0, 0, 0, 194, 160, 108, 239, 95, 202, 30, 14, 40, 0, 0, 0,
            160, 115, 3, 255, 173, 16, 61,
        ];
        let mut bad = good;
        bad[27] ^= 1;
        let mut output = vec![0; 8192];
        assert!(super::super::inflate(&bad, &mut output).is_err());
        let retry = retry_archive(&bad, &mut output, None, 123, None, |buf, _| {
            buf.copy_from_slice(&bad);
            Ok(())
        });
        assert_eq!(retry, Err("incorrect data check"));
        output.fill(0xa5);
        let n = retry_archive(&bad, &mut output, Some("test.rpf"), 123, None, |buf, _| {
            buf.copy_from_slice(&good);
            Ok(())
        })
        .unwrap();
        assert_eq!(n, 4096);
        assert_eq!(&output[..n], &[0x41; 4096]);
        assert!(output[n..].iter().all(|&b| b == 0xa5));
    }

    #[test]
    fn zero_record_diagnosis_requires_two_complete_identical_reads() {
        let zeros = [0; 32];
        let mut damaged = zeros;
        damaged[31] = 1;
        let mut out = [0xa5; 4096];
        let raw = |bytes: &[u8]| super::super::inflate_zlib(bytes, &mut [0; 4096]).unwrap_err();
        for (first, second, expected) in [
            (zeros, zeros, "archive record was all zeros on both reads"),
            (damaged, zeros, raw(&zeros)),
            (zeros, damaged, raw(&damaged)),
            (damaged, damaged, raw(&damaged)),
        ] {
            let result = retry_archive(&first, &mut out, None, 0, None, |buf, _| {
                buf.copy_from_slice(&second);
                Ok(())
            });
            assert_eq!(result, Err(expected));
            assert_eq!(out, [0xa5; 4096]);
        }
        assert_eq!(
            retry_archive(&[], &mut out, None, 0, None, |_, _| panic!("unexpected reread")),
            Err("record size outside archive retry limits")
        );
        assert_eq!(
            retry_archive(&zeros, &mut out, None, 0, None, |_, _| Err((8, INVALID_DATA))),
            Err("archive retry read failed")
        );
        // Exercise the dispatcher with caching disabled and enabled.
        archive(&zeros, 0, 4096, Err(INVALID_DATA));
    }

    #[test]
    fn zero_record_diagnosis_excludes_trailer_bytes_and_preserves_io_errors() {
        let mut out = vec![0xa5; 65536];
        for fail_trailer in [false, true] {
            let read = |buf: &mut [u8], at| {
                if at == 0 {
                    buf.fill(0);
                } else {
                    assert_eq!(at, 32);
                    if fail_trailer {
                        return Err((0, INVALID_DATA));
                    }
                    buf.fill(1);
                }
                Ok(())
            };
            let result = retry_archive(&[0; 32], &mut out, Some("test.rpf"), 0, Some(36), read);
            let why = if fail_trailer {
                "archive retry read failed"
            } else {
                "archive record was all zeros on both reads"
            };
            assert_eq!(result, Err(why));
            assert!(out.iter().all(|&b| b == 0xa5));
        }
    }

    #[test]
    fn failed_reread_never_uses_a_partial_record_or_replaces_the_first_writes() {
        let mut record = compressed(65536);
        let mut out = vec![0xa5; 65536];
        let mut calls = 0;
        let result = retry_archive(&record, &mut out, Some("test.rpf"), 123, Some(4096), |buf, at| {
            calls += 1;
            assert_eq!(at, 123);
            buf[..8].copy_from_slice(&record[..8]);
            Err((8, INVALID_DATA))
        });
        assert_eq!(result, Err("archive retry read failed"));
        assert_eq!(calls, 1);
        assert!(out.iter().all(|&b| b == 0xa5));

        // A different, damaged reread can itself produce all 64 KiB before
        // failing its checksum. None of those writes should escape.
        *record.last_mut().unwrap() ^= 1;
        let result = retry_archive(
            &vec![0; record.len()],
            &mut out,
            Some("test.rpf"),
            123,
            Some(4096),
            |buf, at| {
                if at == 123 {
                    buf.copy_from_slice(&record);
                } else {
                    assert_eq!(at, 123 + record.len() as u64);
                    buf.fill(0);
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        assert!(out.iter().all(|&b| b == 0xa5));
    }

    #[test]
    fn repeated_decode_matches_bytes_and_never_reuses_a_mutated_memory_source() {
        fn serve_with_limit(request: &Request, limit: usize) -> Option<Result<Entry<'_>, HRESULT>> {
            match lookup_with_limit(request, limit) {
                Lookup::Hit(bytes) => Some(Ok(Entry::Decoded(bytes))),
                Lookup::Miss(miss) => Some(super::super::unpacked_source(request, 0, None)
                    .and_then(|source| miss.serve(request, source))),
                Lookup::Direct => None,
            }
        }

        // Two equal-size compressed streams at the same address, shorter than
        // the destination. A cache hit must not change either written length.
        let mut src: [u8; 28] = [
            120, 156, 237, 193, 1, 13, 0, 0, 0, 194, 160, 108, 239, 95, 202, 30, 14, 40, 0, 0, 0,
            160, 115, 3, 255, 173, 16, 61,
        ];
        let mut req = Request {
            options: ZLIB | MEMORY_SOURCE,
            source: src.as_ptr().cast(),
            offset: 0,
            source_size: src.len() as u32,
            destination_size: 8192,
            intermediate_size: 0,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        assert!(matches!(serve_with_limit(&req, 0), Some(Ok(Entry::Uncached(_)))));
        let decoded = |r: &Request| match serve_with_limit(r, MIB).unwrap().unwrap() {
            Entry::Decoded(bytes) => bytes,
            Entry::Uncached(_) => panic!("cacheable stream unexpectedly bypassed the cache"),
            Entry::Replay(_) => panic!("valid stream unexpectedly failed"),
        };
        let first = decoded(&req);
        let again = decoded(&req);
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(first.as_slice(), &[0x41; 4096]);
        src.copy_from_slice(&[
            120, 156, 237, 193, 1, 13, 0, 0, 0, 194, 160, 110, 239, 31, 202, 30, 14, 40, 0, 0, 0,
            160, 115, 3, 15, 60, 32, 61,
        ]);
        req.source = src.as_ptr().cast();
        let changed = decoded(&req);
        assert_eq!(changed.as_slice(), &[0x42; 4096]);
        req.options |= super::super::BCPACK;
        assert!(serve_with_limit(&req, MIB).is_none());
    }

    #[test]
    fn source_ranges_and_output_limits_distinguish_entries() {
        let original = key(1);
        let mut other = original;
        if let Source::File { ref mut offset, .. } = other.source {
            *offset = 65536;
        }
        assert_ne!(original, other);
        if let Source::File {
            ref mut offset,
            ref mut bytes,
            ..
        } = other.source
        {
            *offset = 0;
            *bytes += 1;
        }
        assert_ne!(original, other);
        assert_ne!(original, key(2));
    }
}
