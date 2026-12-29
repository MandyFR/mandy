//! The console's DirectStorage (`XCRDAPI.dll`): a factory that opens files
//! and creates request queues and status arrays the title polls. Its
//! interfaces have grown since 2020 (new interface ids, new slots); the
//! slots here are the ones the title calls, read from its call
//! sites. Slots nobody has needed yet log their offset.
//!
//! Submitted requests of every queue run on one pool of workers, as the
//! console's hardware runs them: in parallel, started in queue order,
//! queues served by weighted round robin over their priorities (about 10x
//! per level, counted in bytes), with at most the staging buffer's worth of
//! compressed source in flight. Each request reads its source (a file or
//! memory), inflates zlib data and/or unpacks BCPack data, and writes the
//! destination, an address (a request whose destination is physical pages
//! fails, [`execute`]). Completion is what stays
//! in order: a status entry is written once every request enqueued before
//! it on its queue has finished, with the first failure (in queue order)
//! since the previous status entry, or success.
//!
//! A BCPack request from a file is served from the decoded-result store
//! when it holds the same request's bytes, and its decoded bytes are kept
//! there when not ([`store`]); every other request is decoded. Switches keep
//! plain zlib requests too, on disk ([`store`]) or in memory
//! ([`inflate_cache`]).
//! Diagnostics builds count the requests and their time ([`stats`]).
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{CStr, c_char, c_void};
use std::os::windows::fs::FileExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use leonida_formats::bcpack::Tables;
use leonida_formats::bcpack_fast::{self, Fast};
use leonida_gpu::mips::Destination;

mod destinations;
mod ecores;
mod inflate_cache;
mod level;
pub mod oldest;
mod paint;
mod realtime;
mod scratch;
mod shield;
mod stats;
mod store;
mod together;

use level::set_worker_priority;
use scratch::Scratch;
use stats::{Phase, Served, Stamp};

use super::xasync::{E_INVALIDARG, E_NOTIMPL, E_PENDING};
use super::xgameruntime::{Guid, HRESULT, Methods, Object, S_OK, add_ref, missing, put};
use crate::{HleModule, hle_export};

/// The factory interface the title asks for.
const FACTORY: Guid = Guid::new(
    0x6295_9d11,
    0xd45f,
    0x4884,
    [0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae],
);
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_HANDLE_EOF)`: the source ends early.
const END_OF_FILE: HRESULT = 0x8007_0026_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_INVALID_DATA)`: a bad compressed stream.
const INVALID_DATA: HRESULT = 0x8007_000D_u32 as i32;

type Out = *mut *mut c_void;

static FACTORY_OBJECT: Object = Object::new("dstorage factory", &FACTORY_VTABLE);

pub extern "system" fn DStorageGetFactory(iid: *const Guid, out: Out) -> HRESULT {
    // SAFETY: the title passes a GUID (null tolerated).
    match unsafe { iid.as_ref() } {
        Some(&iid) if iid == FACTORY => {
            put(out, std::ptr::from_ref(&FACTORY_OBJECT).cast_mut().cast())
        }
        iid => {
            tracing::warn!(iid = ?iid.map(Guid::to_string), "DStorageGetFactory: unknown interface");
            E_NOINTERFACE
        }
    }
}

/// One of our objects with state: the runtime's object header (method
/// table first), a reference count, then `T`.
#[repr(C)]
struct Instance<T> {
    base: Object,
    refs: AtomicU32,
    state: T,
}

impl<T> Instance<T> {
    fn create(base: Object, state: T) -> *mut c_void {
        Box::into_raw(Box::new(Instance {
            base,
            refs: AtomicU32::new(1),
            state,
        }))
        .cast()
    }
}

extern "system" fn add_ref_instance<T>(this: *const Instance<T>) -> u32 {
    // SAFETY: an instance we created and the title still holds.
    unsafe { &*this }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn release<T>(this: *mut Instance<T>) -> u32 {
    // SAFETY: as above.
    let left = unsafe { &*this }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference; created by `Instance::create`.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

fn iid_text(iid: *const Guid) -> String {
    // SAFETY: the title passes a GUID (null tolerated).
    unsafe { iid.as_ref() }.map_or_else(|| "null".into(), Guid::to_string)
}

/// `HRESULT_FROM_WIN32` of a host error.
fn from_win32(error: &std::io::Error) -> HRESULT {
    error
        .raw_os_error()
        .map_or(E_INVALIDARG, |e| (0x8007_0000 | (e as u32 & 0xffff)) as i32)
}

// The factory.

type Factory = *const Object;

/// Opens `path` for reading; the file object owns the handle.
extern "system" fn open_file(_: Factory, path: *const u16, iid: *const Guid, out: Out) -> HRESULT {
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const OPEN_EXISTING: u32 = 3;
    if path.is_null() {
        return E_INVALIDARG;
    }
    // Goes through `files`, so paths on our virtual drives work too.
    let handle = super::files::CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ,
        std::ptr::null(),
        OPEN_EXISTING,
        0,
        std::ptr::null_mut(),
    );
    // SAFETY: the title passes a NUL-terminated path.
    let name = unsafe {
        let len = (0..).take_while(|&i| *path.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(path, len))
    };
    if handle as isize == -1 {
        let error = std::io::Error::last_os_error();
        tracing::warn!(path = name, %error, "dstorage: opening a file failed");
        return from_win32(&error);
    }
    // SAFETY: a handle we just opened and nobody else owns.
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let seeks = seek_penalty(&file);
    tracing::debug!(path = name, iid = iid_text(iid), seek_penalty = ?seeks, "dstorage: file opened");
    let id = store::FileId::of(&name, &file);
    let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), File::new(file, seeks, id));
    put(out, file)
}

/// `(capacity, name, iid, out)`.
extern "system" fn create_status_array(
    _: Factory,
    capacity: u32,
    name: *const c_char,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    tracing::debug!(
        capacity,
        name = text(name),
        iid = iid_text(iid),
        "dstorage: status array"
    );
    let array = Instance::create(
        Object::new("dstorage status array", &STATUS_VTABLE),
        StatusArray::new(capacity as usize, waited_first() || realtime::ring_order()),
    );
    put(out, array)
}

/// The queue's description: as in 2020 (source type, capacity, priority,
/// name), plus a field the title sets to 1.
#[repr(C)]
struct QueueDesc {
    source_type: u64,
    capacity: u16,
    priority: i8,
    name: *const c_char,
    unknown: u64,
}

extern "system" fn create_queue(
    _: Factory,
    desc: *const QueueDesc,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    // SAFETY: the title passes its description (null tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let name = text(desc.name);
    tracing::debug!(
        source = desc.source_type,
        capacity = desc.capacity,
        priority = desc.priority,
        name,
        unknown = desc.unknown,
        iid = iid_text(iid),
        "dstorage: queue"
    );
    let Some(scheduler) = scheduler() else {
        return E_OUTOFMEMORY;
    };
    let mut lanes = scheduler.lock();
    let id = lanes.next_id;
    lanes.next_id += 1;
    let lane = Lane::new(desc.priority, desc.capacity);
    lanes.lanes.insert(id, lane);
    drop(lanes);
    put(
        out,
        Instance::create(Object::new("dstorage queue", &QUEUE_VTABLE), Queue::new(id)),
    )
}

fn staging_override() -> Option<u64> {
    static BYTES: OnceLock<Option<u64>> = OnceLock::new();
    *BYTES.get_or_init(|| {
        std::env::var("LEONIDA_DSTORAGE_STAGING_MB")
            .or_else(|_| std::env::var("DARNER_DSTORAGE_STAGING_MB"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|mb| mb.clamp(16, 512) << 20)
    })
}

/// The title asks for 32 MiB and stops if this fails.
extern "system" fn set_staging_buffer_size(_: Factory, size: u32) -> HRESULT {
    let effective = staging_override().unwrap_or_else(|| u64::from(size));
    tracing::debug!(requested = size, effective, "dstorage: staging buffer size");
    if let Some(scheduler) = scheduler() {
        scheduler.lock().staging = effective;
    }
    S_OK
}

fn text(name: *const c_char) -> String {
    if name.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated name from the title.
    unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned()
}

static FACTORY_VTABLE: Methods<16> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),            // 0x18 (2020: queue creation)
    open_file as *const (),               // 0x20
    create_status_array as *const (),     // 0x28
    missing::<6> as *const (),            // 0x30 (2020: CPU affinity)
    missing::<7> as *const (),            // 0x38 (2020: debug flags)
    set_staging_buffer_size as *const (), // 0x40
    missing::<9> as *const (),
    create_queue as *const (), // 0x50
    missing::<11> as *const (),
    missing::<12> as *const (),
    missing::<13> as *const (),
    missing::<14> as *const (),
    missing::<15> as *const (),
]);

// Files.

struct File {
    /// This opening's number, never another's: what decoded bytes kept in
    /// memory are found by.
    generation: u64,
    /// The file's length, if it could be read at its opening (nobody writes
    /// it while it is open: `FILE_SHARE_READ`).
    length: Option<u64>,
    file: std::fs::File,
    /// Handles the workers read through, reopened from `file` and given
    /// back after each read. A synchronous handle runs one read at a time,
    /// so workers sharing `file` would wait for each other's reads.
    readers: Mutex<Vec<std::fs::File>>,
    /// No more handles are opened: `file` is on a drive that seeks (or one
    /// the host can't tell), or the host refused to reopen it. Reads that
    /// find `readers` empty go through `file`, one at a time as before.
    no_readers: AtomicBool,
    /// What the decoded-result store knows it by (`None`: its size and
    /// time could not be read; nothing of it is stored).
    id: Option<store::FileId>,
}

impl File {
    /// `seeks`: whether the drive under `file` pays for seeks (`None`: the
    /// host can't tell). Reads go side by side only where it's known not to.
    fn new(file: std::fs::File, seeks: Option<bool>, id: Option<store::FileId>) -> Self {
        static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        File {
            generation: OPENED.fetch_add(1, Ordering::Relaxed),
            length: file.metadata().ok().map(|m| m.len()),
            file,
            readers: Mutex::new(Vec::new()),
            no_readers: AtomicBool::new(seeks != Some(false)),
            id,
        }
    }

    /// A handle of its own for one read: a returned one, else `file`
    /// reopened (`None` if the host refuses; read through `file` then).
    fn reader(&self) -> Option<std::fs::File> {
        if let Some(reader) = self.readers.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            return Some(reader);
        }
        if self.no_readers.load(Ordering::Relaxed) {
            return None;
        }
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, ReOpenFile};
        const GENERIC_READ: u32 = 0x8000_0000;
        // SAFETY: `file` is an open handle; the new one is ours alone.
        let handle = unsafe { ReOpenFile(self.file.as_raw_handle(), GENERIC_READ, FILE_SHARE_READ, 0) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            if !self.no_readers.swap(true, Ordering::Relaxed) {
                tracing::debug!(error = %std::io::Error::last_os_error(), "dstorage: reopening a file failed");
            }
            return None;
        }
        // SAFETY: a handle we just opened and nobody else owns.
        Some(unsafe { std::fs::File::from_raw_handle(handle) })
    }

    /// Fills `out` from the file's byte `at` on, through a handle of its own if
    /// it can.
    fn read_at(&self, out: &mut [u8], at: u64) -> Result<(), HRESULT> {
        let reader = self.reader();
        let file = reader.as_ref().unwrap_or(&self.file);
        let read = read_exact_at(file, out, at).map_err(|(_, hr)| hr);
        if let Some(reader) = reader {
            self.readers.lock().unwrap_or_else(|e| e.into_inner()).push(reader);
        }
        read
    }
}

/// Whether the drive under `file` pays for seeks (a spinning disk), where
/// reads side by side could cost more seeks than they save. `None` if the
/// host can't tell.
fn seek_penalty(file: &std::fs::File) -> Option<bool> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFinalPathNameByHandleW, OPEN_EXISTING, VOLUME_NAME_GUID,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY,
        StorageDeviceSeekPenaltyProperty,
    };
    // `\\?\Volume{...}\the\path`: the volume is the part before the 4th `\`.
    let mut path = vec![0u16; 512];
    loop {
        // SAFETY: `path` holds `path.len()` characters.
        let n = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), path.as_mut_ptr(), path.len() as u32, VOLUME_NAME_GUID)
        } as usize;
        match n {
            0 => return None,
            n if n >= path.len() => path.resize(n + 1, 0),
            n => break path.truncate(n),
        }
    }
    let end = path.iter().enumerate().filter(|&(_, &c)| c == u16::from(b'\\')).nth(3)?.0;
    path.truncate(end);
    path.push(0);
    // SAFETY: a NUL-terminated path; no access is asked, only queries.
    let handle = unsafe {
        CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: a handle we just opened and nobody else owns; closed on drop.
    let volume = unsafe { std::fs::File::from_raw_handle(handle) };
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut answer = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut size = 0u32;
    // SAFETY: both buffers are the sizes passed; the call is synchronous.
    let ok = unsafe {
        DeviceIoControl(
            volume.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&raw const query).cast(),
            size_of_val(&query) as u32,
            (&raw mut answer).cast(),
            size_of_val(&answer) as u32,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    (ok != 0 && size as usize >= size_of_val(&answer)).then_some(answer.IncursSeekPenalty)
}

static FILE_VTABLE: Methods<8> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<File> as *const (),
    release::<File> as *const (),
    missing::<3> as *const (),
    missing::<4> as *const (),
    missing::<5> as *const (),
    missing::<6> as *const (),
    missing::<7> as *const (),
]);

// Status arrays.

struct StatusArray {
    entries: Box<[AtomicI32]>,
    /// Since when the title waits for each entry, for [`Lanes::waited_for`]
    /// and [`Lanes::asked_for`] (empty where both are off): 0 for an entry
    /// never enqueued, an odd number of its own for one enqueued and not asked
    /// for since, else twice the microseconds ([`clock_us`]) of the first time
    /// it was asked for.
    waits: Box<[AtomicU64]>,
}

impl StatusArray {
    fn new(capacity: usize, waits: bool) -> Self {
        Self {
            entries: (0..capacity).map(|_| AtomicI32::new(S_OK)).collect(),
            waits: (0..if waits { capacity } else { 0 }).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    /// Entry `index` is pending from here on; false if there is none.
    fn begin(&self, index: usize) -> bool {
        let Some(entry) = self.entries.get(index) else { return false };
        if let Some(wait) = self.waits.get(index) {
            // A number no other use of the entry had: a question that began
            // before the entry was used again cannot note its time on it.
            static NEXT: AtomicU64 = AtomicU64::new(1);
            wait.store(NEXT.fetch_add(2, Ordering::Relaxed), Ordering::Release);
        }
        entry.store(E_PENDING, Ordering::Release);
        true
    }

    /// The title asks for entry `index`; `now` ([`clock_us`]) is asked for only
    /// at the first question while it is pending.
    fn asked(&self, index: usize, now: impl FnOnce() -> u64) -> HRESULT {
        let Some(entry) = self.entries.get(index) else { return E_INVALIDARG };
        let Some(wait) = self.waits.get(index) else { return entry.load(Ordering::Acquire) };
        let seen = wait.load(Ordering::Acquire);
        let result = entry.load(Ordering::Acquire);
        if result == E_PENDING && seen & 1 != 0 {
            let _ = wait.compare_exchange(seen, now() << 1, Ordering::Relaxed, Ordering::Relaxed);
        }
        result
    }
}

/// Microseconds since the first question, from 1 on.
fn clock_us() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    1 + START.get_or_init(Instant::now).elapsed().as_micros() as u64
}

type Array = *mut Instance<StatusArray>;

/// The result of the requests before entry `index`: pending, the first
/// failure, or success.
extern "system" fn status_result(this: Array, index: u32) -> HRESULT {
    // SAFETY: an array we created and the title still holds.
    unsafe { &*this }.state.asked(index as usize, clock_us)
}

/// The title polls this (entry 0, a `Sleep(1)` loop) and never
/// reads the result itself.
extern "system" fn is_complete(this: Array, index: u32) -> bool {
    status_result(this, index) != E_PENDING
}

static STATUS_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<StatusArray> as *const (),
    release::<StatusArray> as *const (),
    is_complete as *const (),   // 0x18
    status_result as *const (), // 0x20
]);

// Queues.

/// A queue object: its lane in the scheduler.
struct Queue {
    id: u64,
    ahead: Mutex<Ahead>,
}

/// The reads into mip handles' buffers the title enqueued since the last look at
/// the queue's lane ([`queue`]), behind everything in it: they wait for the
/// title's Submit there or here alike, and nobody asks for them before it. So
/// the title's thread puts a batch on its queue without the scheduler's lock,
/// which every worker takes twice a read.
#[derive(Default)]
struct Ahead {
    commands: Vec<Command>,
    /// How many may wait here before the lane is looked at again: the room it
    /// had at the last look. (The workers only make more.)
    room: usize,
}

// SAFETY: as for `Lane`.
unsafe impl Send for Ahead {}

impl Queue {
    fn new(id: u64) -> Queue {
        Queue { id, ahead: Mutex::default() }
    }

    fn ahead(&self) -> MutexGuard<'_, Ahead> {
        self.ahead.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends the queue ([`close_lane`]), what waits ahead of its lane first put
    /// into it.
    fn close(&self) {
        let mut ahead = self.ahead();
        if let Some(scheduler) = scheduler() {
            let unrun = scheduler.lock().take_ahead(self.id, &mut ahead);
            unrun.into_iter().for_each(drop_unrun);
        }
        ahead.room = 0;
        drop(ahead);
        close_lane(self.id);
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.close();
    }
}

type QueueRef = *const Instance<Queue>;

/// Every queue's requests, run by a pool of workers.
struct Scheduler {
    lanes: Mutex<Lanes>,
    /// Requests to start, or staging space freed.
    work: Condvar,
    /// A request finished (for full queues and `close`).
    finished: Condvar,
    /// Workers that started; zero when every spawn failed, so
    /// [`scheduler`] reports none instead of queueing work no worker runs.
    workers_started: AtomicUsize,
}

/// Priority weights per class (low, normal, high and real-time), as the
/// console's: about 10x per level, counted against request sizes.
const PRIORITY_CLASSES: usize = 4;
const COST: [u64; PRIORITY_CLASSES] = [1000, 100, 10, 1];
/// The classes of the reads the title needs soon, and in the frame.
const HIGH: usize = 2;
const REAL_TIME: usize = 3;
/// The console's default staging buffer.
const STAGING: u64 = 32 << 20;
/// Maximum smaller requests that may bypass a blocked minimum-virtual-time
/// winner before `Lanes::start` pauses bypasses so in-flight staging drains.
const MAX_HOL_BYPASS: usize = 4;

/// The end of a real-time batch the title waits for goes first
/// ([`Lanes::waited_for`]): once the title has asked for it for this long
/// (microseconds), with at most this many reads left to start, and at most
/// this many times in a row before the lane whose turn it is.
const WAITED_US: u64 = 50_000;
const WAITED_TAIL: usize = 32;
const WAITED_IN_A_ROW: u8 = 3;

/// `LEONIDA_DSTORAGE_WAITED_FIRST`: on unless turned off, read once.
fn waited_first() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_DSTORAGE_WAITED_FIRST");
        tracing::info!(on, "dstorage: the end of a real-time batch the title waits for goes first (LEONIDA_DSTORAGE_WAITED_FIRST)");
        on
    })
}

/// A read went before the lane whose turn it was: counted, and said at each
/// power of two.
fn went_first() {
    static TIMES: AtomicU64 = AtomicU64::new(0);
    let times = TIMES.fetch_add(1, Ordering::Relaxed) + 1;
    if times.is_power_of_two() {
        tracing::info!(times, "dstorage: reads of a real-time batch the title waited for went first (LEONIDA_DSTORAGE_WAITED_FIRST)");
    }
}

#[derive(Clone, Copy)]
struct BlockedWinner {
    lane: u64,
    seq: u64,
    bypasses: usize,
}

struct Lanes {
    lanes: HashMap<u64, Lane>,
    destinations: destinations::Destinations,
    next_id: u64,
    /// Submission order over all queues.
    next_seq: u64,
    /// Bytes of staging held by running requests, and the limit.
    staged: u64,
    staging: u64,
    /// A start waited for staging space since the last finish.
    starved: bool,
    /// Blocked minimum-virtual-time winner and its bypass count for HoL fairness.
    blocked: Option<BlockedWinner>,
    /// [`waited_first`], and the reads started so since the lane whose turn it
    /// was last had it.
    waited_first: bool,
    waited_in_a_row: u8,
    /// [`realtime::ring_order`], and what the real-time queues did.
    ring_order: bool,
    batches: realtime::Batches,
    /// Weighted round robin: each class's virtual time (bytes × cost), and
    /// the time of the last start; within a class, the lane clock of the
    /// last start.
    clock: [u64; PRIORITY_CLASSES],
    now: u64,
    lane_now: [u64; PRIORITY_CLASSES],
    /// Primary workers started, and how many of them run a read now: only
    /// they count toward urgent-read contention ([`Lanes::burst_needed`]).
    primary_workers: usize,
    busy_primaries: usize,
    /// Queued reads from which the overflow workers help; none when no
    /// overflow worker started (`LEONIDA_DSTORAGE_BURST` off: the default).
    burst_threshold: Option<usize>,
    /// Threads waiting on `Scheduler::finished` (a full queue, `close_lane`):
    /// a finish wakes that condition only when one waits.
    finished_waiters: usize,
}

/// A queue's requests in the scheduler.
struct Lane {
    class: usize,
    capacity: usize,
    /// Bytes started, for round robin among the lanes of a class.
    clock: u64,
    /// Enqueued, not yet submitted.
    unsubmitted: Vec<Command>,
    /// Submitted, by sequence number: reads not started (with when they
    /// were submitted, and their destination: [`Command::Read`]), status
    /// entries not written, reads running, and failures not yet reported.
    reads: VecDeque<(u64, QueuedRequest, Submission, Option<Destination>)>,
    statuses: VecDeque<(u64, Status)>,
    /// Reads running, each with its destination range if it names an
    /// address ([`Request::address_destination`]).
    running: BTreeMap<u64, Option<(usize, usize)>>,
    failures: BTreeMap<u64, HRESULT>,
    closed: bool,
}

// SAFETY: requests point into title memory and our own objects; file sources
// and status arrays count their references atomically, and title buffers stay
// valid until the title has seen them complete.
unsafe impl Send for Lane {}

/// When a batch of reads was submitted: for the diagnostics' ages, and for
/// [`ReadBoost`].
#[derive(Clone, Copy)]
struct Submission {
    stamp: Stamp,
    at: Instant,
}

/// A read a worker runs.
struct Job {
    lane: u64,
    seq: u64,
    /// Run by an overflow worker ([`burst_workers_for`]).
    burst: bool,
    /// Its worker goes on with another read it took with this one ([`together`]).
    more: bool,
    request: QueuedRequest,
    /// Its destination ([`Command::Read`]), taken when it has run.
    into: Option<Destination>,
    staging: u64,
    queued: Stamp,
    boost: ReadBoost,
    /// The frame waits for it ([`shield`]).
    wanted: bool,
}

// SAFETY: as for `Lane`.
unsafe impl Send for Job {}

#[cfg(windows)]
fn total_ram_gib() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` is initialized to the struct size and Windows fills the buffer.
    (unsafe { GlobalMemoryStatusEx(&mut mem) } != 0).then_some(mem.ullTotalPhys >> 30)
}

#[cfg(not(windows))]
fn total_ram_gib() -> Option<u64> {
    None
}

/// Physical-RAM worker tiers matching `leonida_gpu::pipeline::make::memory_cap`.
///
/// Unset `LEONIDA_DSTORAGE_WORKERS` shares system RAM with concurrent host
/// D3D12 pipeline compilation (~400–600 MiB working set per compile worker,
/// capped by the same tiers) and DirectStorage staging (`STAGING` = 32 MiB
/// default, plus per-worker decode allocations and thread stacks). Bounding
/// default decompression workers to `memory_cap(ram_gib)` (4 at <=16 GiB,
/// 6 at <=24 GiB, 12 at <=32 GiB, 16 at <=64 GiB, 24 above, 8 if unknown;
/// `GlobalMemoryStatusEx` rounds `ullTotalPhys >> 30` down, so 16/24/32/64 GiB
/// hosts typically report 15/23/31/63 GiB) prevents thread/allocator pressure
/// on high-core-count, 16–32 GiB PCs while workers run at
/// `THREAD_PRIORITY_BELOW_NORMAL`. Explicit `LEONIDA_DSTORAGE_WORKERS` /
/// `DARNER_DSTORAGE_WORKERS` stays uncapped by RAM (`clamp(1, 64)`).
fn memory_cap(ram_gib: Option<u64>) -> usize {
    match ram_gib {
        Some(gb) if gb <= 16 => 4,
        Some(gb) if gb <= 24 => 6,
        Some(gb) if gb <= 32 => 12,
        Some(gb) if gb <= 64 => 16,
        Some(_) => 24,
        None => 8,
    }
}

fn dstorage_workers_for(ram_gib: Option<u64>, parallelism: usize) -> usize {
    parallelism.max(1).min(memory_cap(ram_gib))
}

/// Cards with this much dedicated memory or less (8.5 GiB, in MiB) get at
/// most [`SMALL_CARD_WORKERS`] by default.
const SMALL_CARD_MB: u64 = 8704;

/// Below this dedicated memory (2 GiB, in MiB) the previous default is kept:
/// most APUs and integrated GPUs report 128 to 512 MiB. An APU whose memory
/// reserved in the BIOS is 2 to 8.5 GiB (ROG Ally or Ally X, Legion Go, 780M
/// mini-PCs) reports that size in `DedicatedVideoMemory`, so it is treated as
/// a small card and gets at most [`SMALL_CARD_WORKERS`], which was not
/// measured on those machines; with 16 GiB of RAM or less they already had 4
/// ([`memory_cap`]). A 2 GB NVIDIA card reports about 2047 MiB and so keeps
/// the previous default too, of no practical effect below the minimum
/// configuration.
const SMALL_CARD_MIN_MB: u64 = 2048;

/// Default decompression workers at most on a card of [`SMALL_CARD_MIN_MB`]
/// to [`SMALL_CARD_MB`]. Measured: with 16 workers an RTX 4070 Laptop (4K)
/// stayed in a slow state (about -30 % fps for the whole run) 3 of 3 runs and
/// an RTX 4060 (1440p) 5 of 6; with 4 the 4070 was fast 2 of 3 (+29 % fps on
/// average, -56 % frames over 100 ms) and the 4060 2 of 2. Loading took no
/// longer on 6 or 24 cores. Without the slow state (4060, 1080p) 4 workers
/// gain nothing and may cost 0.5 fps; an RTX 5090 (not concerned) had equal
/// fps and fewer long frames.
const SMALL_CARD_WORKERS: usize = 4;

/// Why [`workers_choice`] gave its count (the start-up INFO line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkersWhy {
    /// `LEONIDA_DSTORAGE_WORKERS` / `DARNER_DSTORAGE_WORKERS` set.
    Explicit,
    /// No explicit count, a card of [`SMALL_CARD_MIN_MB`] to [`SMALL_CARD_MB`].
    SmallCard,
    /// No explicit count, a bigger card, an APU or integrated GPU, or its
    /// memory not known.
    Default,
    /// No explicit count: by the processor ([`streaming_workers`]).
    Streaming,
}

impl WorkersWhy {
    const fn name(self) -> &'static str {
        match self {
            Self::Explicit => "explicit",
            Self::SmallCard => "small card (\u{2264} 8.5 GiB)",
            Self::Default => "default",
            Self::Streaming => "by the processor (LEONIDA_STREAMING_WORKERS)",
        }
    }
}

/// Decompression workers: an `explicit` count wins (clamped to 1..=64);
/// otherwise a card of `vram_mb` from [`SMALL_CARD_MIN_MB`] to
/// [`SMALL_CARD_MB`] gets at most [`SMALL_CARD_WORKERS`], and a bigger card,
/// an APU or integrated GPU (below [`SMALL_CARD_MIN_MB`]) or one whose memory
/// is not known (`None`) keeps `default` ([`dstorage_workers_for`]).
fn workers_choice(explicit: Option<usize>, vram_mb: Option<u64>, default: usize) -> (usize, WorkersWhy) {
    match (explicit, vram_mb) {
        (Some(n), _) => (n.clamp(1, 64), WorkersWhy::Explicit),
        (None, Some(mb)) if (SMALL_CARD_MIN_MB..=SMALL_CARD_MB).contains(&mb) => (default.min(SMALL_CARD_WORKERS), WorkersWhy::SmallCard),
        (None, _) => (default, WorkersWhy::Default),
    }
}

// Workers by the processor (`LEONIDA_STREAMING_WORKERS`, on by default).
//
// A burst of ordinary reads can take every logical processor beside the
// title's threads and the list translation. So the count capped by installed
// memory ([`dstorage_workers_for`]) is held lower where the workers share the
// frame's cores, and overflow workers, which sleep while the streaming is
// light ([`Lanes::burst_needed`]), come beside them. A hybrid processor has
// cores to spare for them: up to eight workers there, and no overflow ones.
// The card's memory has no say: a card of 8 GB may get more than the four of
// [`SMALL_CARD_WORKERS`]. An explicit `LEONIDA_DSTORAGE_WORKERS` wins, and
// `LEONIDA_STREAMING_WORKERS=0` gives back the counts of [`workers_choice`]
// and `LEONIDA_DSTORAGE_BURST`.
// Adapted from a GPL-3.0-or-later port.

/// `LEONIDA_STREAMING_WORKERS`: the counts by the processor (comment above).
fn streaming_on() -> bool {
    leonida_core::switch::on_by_default("LEONIDA_STREAMING_WORKERS")
}

/// Primary workers for `base` default ones on a processor of `parallelism`
/// threads, `ecores` of them on spare efficiency cores
/// (`placement::spare_processors`).
fn streaming_workers(base: usize, parallelism: usize, ecores: usize) -> usize {
    if ecores >= 8 {
        base.min(8)
    } else if ecores >= 4 {
        base.min(4)
    } else if parallelism <= 16 {
        base.min(2)
    } else if parallelism <= 24 {
        base.min(4)
    } else {
        base
    }
}

/// Overflow workers beside `primary` of `base` default ones: two at most,
/// none on a hybrid processor.
fn streaming_overflow(base: usize, primary: usize, ecores: usize) -> usize {
    if ecores >= 4 { 0 } else { base.saturating_sub(primary).min(2) }
}

// Overflow workers without that (`LEONIDA_DSTORAGE_BURST`, off by default; it
// counts only with `LEONIDA_STREAMING_WORKERS=0`).
//
// On a CPU of 12 threads or fewer with one kind of core, a burst of ordinary
// reads (a cold drive)
// can take every logical processor beside the title's threads and the list
// translation. With the switch on, such a CPU runs two primary workers and
// up to two overflow workers that sleep while the streaming is light and
// help only when reads pile up ([`Lanes::burst_needed`]: the queued reads
// reach twice the primaries, at least 4) or when a High or Realtime read
// waits while every primary is busy. An explicit `LEONIDA_DSTORAGE_WORKERS`
// keeps its count and no overflow worker, and so does a hybrid processor
// (4 efficiency-core processors or more: `placement::efficiency_processors`),
// whose slower cores already take background work. What is read and decoded is the
// same; only which thread runs it changes.
// Adapted from skuza-oss/vodka v0.7.3, GPL-3.0-or-later.

/// `LEONIDA_DSTORAGE_BURST`: overflow workers on small CPUs (comment above);
/// off by default.
fn burst_on() -> bool {
    leonida_core::switch::on("LEONIDA_DSTORAGE_BURST")
}

/// Primary and overflow workers for `base` default workers on a CPU of
/// `parallelism` threads, `ecores` of them on efficiency cores, with the
/// switch `on`: two primaries and up to two overflow workers on 12 threads
/// or fewer with fewer than 4 efficiency-core processors; `base` and none
/// otherwise.
fn burst_workers_for(base: usize, parallelism: usize, ecores: usize, on: bool) -> (usize, usize) {
    if !on || parallelism > 12 || ecores >= 4 {
        return (base, 0);
    }
    let primary = base.min(2);
    (primary, base.saturating_sub(primary).min(2))
}

/// Spends the spawn attempts on primaries first: a failed attempt never
/// leaves the only surviving worker an overflow one, which waits for a
/// backlog. `spawn(i, overflow)` starts worker `i`. The primaries and the
/// overflow workers started; none when none started.
fn spawn_workers(primary: usize, burst: usize, mut spawn: impl FnMut(usize, bool) -> bool) -> Option<(usize, usize)> {
    let mut started = 0;
    for i in 0..primary + burst {
        if spawn(i, started >= primary) {
            started += 1;
        }
    }
    (started != 0).then_some((started.min(primary), started.saturating_sub(primary)))
}

/// Reads run by overflow workers since the start.
static BURST_RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The scheduler, with its workers started on first use; `None` if not
/// even one worker could start.
fn scheduler() -> Option<&'static Scheduler> {
    static SCHEDULER: OnceLock<Option<Scheduler>> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let scheduler = SCHEDULER
        .get_or_init(|| {
            Some(Scheduler {
                lanes: Mutex::new(Lanes {
                    lanes: HashMap::new(),
                    destinations: Default::default(),
                    next_id: 0,
                    next_seq: 0,
                    staged: 0,
                    staging: staging_override().unwrap_or(STAGING),
                    starved: false,
                    blocked: None,
                    waited_first: waited_first(),
                    waited_in_a_row: 0,
                    ring_order: realtime::ring_order(),
                    batches: Default::default(),
                    clock: [0; PRIORITY_CLASSES],
                    now: 0,
                    lane_now: [0; PRIORITY_CLASSES],
                    primary_workers: 0,
                    busy_primaries: 0,
                    burst_threshold: None,
                    finished_waiters: 0,
                }),
                work: Condvar::new(),
                finished: Condvar::new(),
                workers_started: AtomicUsize::new(0),
            })
        })
        .as_ref()?;
    STARTED.call_once(|| {
        leonida_gpu::storage_reads_free(move || leonida_gpu::lock_is_free(&scheduler.lanes));
        let parallelism = leonida_core::processors().map_or(4, |n| n.get());
        let default_workers = dstorage_workers_for(total_ram_gib(), parallelism);
        let explicit = std::env::var("LEONIDA_DSTORAGE_WORKERS")
            .or_else(|_| std::env::var("DARNER_DSTORAGE_WORKERS"))
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok());
        let by_processor = explicit.is_none() && streaming_on();
        let asked_burst = explicit.is_none() && !by_processor && burst_on();
        // The card read by DXGI without a device (the scheduler can start
        // before it): the first hardware adapter in HIGH_PERFORMANCE order,
        // as `create_host_device` takes it, except in two rare cases where
        // the layer takes another one (that first card lacks enhanced
        // barriers, or it is a remote adapter, which `hwinfo` skips and the
        // layer does not). 0 MiB is "not known".
        let vram_mb = (explicit.is_none() && !by_processor)
            .then(|| crate::settings::recommend::hardware().vram_mb)
            .filter(|&mb| mb > 0);
        let (chosen, why) = if by_processor {
            (default_workers, WorkersWhy::Streaming)
        } else {
            workers_choice(explicit, vram_mb, default_workers)
        };
        let (workers, burst) = match why {
            WorkersWhy::Explicit => (chosen, 0),
            WorkersWhy::Streaming => {
                let ecores = crate::modules::placement::spare_processors();
                let primary = streaming_workers(chosen, parallelism, ecores);
                (primary, streaming_overflow(chosen, primary, ecores))
            }
            WorkersWhy::SmallCard | WorkersWhy::Default => {
                let ecores = if asked_burst { crate::modules::placement::efficiency_processors() } else { 0 };
                burst_workers_for(chosen, parallelism, ecores, asked_burst)
            }
        };
        let (started, burst_started) = spawn_workers(workers, burst, |i, overflow| {
            let name = if overflow { format!("dstorage burst {i}") } else { format!("dstorage {i}") };
            std::thread::Builder::new()
                .name(name)
                .spawn(move || work(scheduler, overflow, i))
                .is_ok()
        })
        .unwrap_or((0, 0));
        {
            let mut lanes = scheduler.lock();
            lanes.primary_workers = started;
            lanes.burst_threshold = (burst_started > 0).then_some((started * 2).max(4));
        }
        scheduler.workers_started.store(started + burst_started, Ordering::Release);
        tracing::info!(
            workers = started,
            burst = burst_started,
            reason = why.name(),
            card_mb = %match (why, vram_mb) {
                (WorkersWhy::Explicit | WorkersWhy::Streaming, _) => "not read".to_owned(),
                (_, Some(mb)) => mb.to_string(),
                (_, None) => "not known".to_owned(),
            },
            "dstorage: decompression workers"
        );
        if asked_burst {
            tracing::info!(
                primary = started,
                overflow = burst_started,
                threads = parallelism,
                "dstorage: overflow workers help the primaries only when reads pile up or an urgent read waits \
                 (LEONIDA_DSTORAGE_BURST; none above 12 threads or on a hybrid processor)"
            );
        }
        #[cfg(feature = "diagnostics")]
        leonida_gpu::on_report(stats::report);
    });
    available(scheduler)
}

/// The scheduler itself once a worker runs; none when none started, so
/// requests fail instead of waiting on `finished` for a worker that never ran.
fn available(scheduler: &'static Scheduler) -> Option<&'static Scheduler> {
    (scheduler.workers_started.load(Ordering::Acquire) > 0).then_some(scheduler)
}

impl Scheduler {
    fn lock(&self) -> MutexGuard<'_, Lanes> {
        // (A wait for it that lasts is said, with who took it last.)
        let lanes = leonida_gpu::WatchedLock::Reads.lock(&self.lanes);
        #[cfg(test)]
        level::tests::note(level::tests::At::Locked);
        lanes
    }
}

/// Keeps BCPack requests' decoded bytes in `dir` (a folder of the cache)
/// across runs ([`store`]).
pub fn use_cache(dir: std::path::PathBuf) {
    store::open(dir);
}

/// Requests waiting for a worker and running, over every queue.
#[cfg(feature = "diagnostics")]
fn depth_now() -> (usize, usize) {
    let Some(scheduler) = scheduler() else {
        return (0, 0);
    };
    let lanes = scheduler.lock();
    lanes
        .lanes
        .values()
        .fold((0, 0), |(w, r), l| (w + l.reads.len(), r + l.running.len()))
}

/// [`execute`], with a panic in decoding (inflate, BCPack, a copy) turned into
/// a failed request: the worker goes on to [`Lanes::finish`], which reports
/// the failure in the status entry, returns the staging and wakes the
/// waiters, and then serves the next request. Without it the thread dies
/// with the request still running: its status is never written and its
/// staging never returned, and the title waits for it forever.
fn serve(request: &Request, into: Option<&Destination>, span: Option<&together::Span>) -> Result<Served, HRESULT> {
    // `AssertUnwindSafe`: `execute` takes the request and destination by
    // shared reference and owns its buffers, which unwind with it; what it
    // shares (the file's handle list, stats cells, the destination guard) is
    // behind a lock or atomics, and a poisoned lock is read through
    // (`unwrap_or_else(into_inner)`). The scheduler's lock is not held here.
    let run = std::panic::AssertUnwindSafe(|| {
        #[cfg(test)]
        if request.tag == tests_support::PANIC_TAG {
            panic!("injected decode panic");
        }
        execute(request, into, span)
    });
    match std::panic::catch_unwind(run) {
        Ok(result) => result,
        Err(payload) => {
            // Once per site: a bad stream can repeat for every request.
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                let panic = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("non-text payload");
                tracing::error!(
                    options = format_args!("{:#x}", request.options),
                    destination_size = request.destination_size,
                    source_size = request.source_size,
                    panic,
                    "dstorage: decoding a request panicked: it fails with E_FAIL and the worker goes on (further \
                     panics are not logged)"
                );
            });
            Err(E_FAIL)
        }
    }
}

#[cfg(test)]
mod tests_support {
    /// A request tag for which [`super::serve`] panics before decoding.
    pub(super) const PANIC_TAG: u64 = 0x5041_4E49_4300_0001;
}

// The workers' priority (`LEONIDA_DSTORAGE_PRIORITY`, on by default).
//
// A read runs below the title's threads, whatever waits: on a processor the
// frame fills, one the title needs soon waits behind all of them. With the
// switch on, a worker's priority goes by the read it runs: one that has waited
// long, or stands in a long queue, runs at the title's threads' priority, and
// on a processor with room (more than 16 threads) the first two workers run
// above it; on others only the first does, for a read that is late. Before and
// after its read a worker is level with the title's threads, and sleeps so
// ([`level`]). (Windows lifts any thread it wakes from a wait for a moment:
// priorities say who goes first between threads that have run for a while.)
// Source: `docs/credits.md`.

/// `LEONIDA_DSTORAGE_PRIORITY`, read once.
fn priorities() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(test)
        || *ON.get_or_init(|| {
            let on = leonida_core::switch::on_by_default("LEONIDA_DSTORAGE_PRIORITY");
            if on {
                tracing::info!("dstorage: workers' priority by the read they run (LEONIDA_DSTORAGE_PRIORITY)");
            }
            on
        })
}

const BELOW_NORMAL: i32 = windows_sys::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL;
const NORMAL: i32 = windows_sys::Win32::System::Threading::THREAD_PRIORITY_NORMAL;
const ABOVE_NORMAL: i32 = windows_sys::Win32::System::Threading::THREAD_PRIORITY_ABOVE_NORMAL;

/// How much a read asks of the worker that runs it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReadBoost {
    None,
    Normal,
    Urgent,
}

impl ReadBoost {
    fn for_read(burst: bool, waiting: usize, class: usize, age: Duration) -> Self {
        if age >= Duration::from_millis(30) || class >= 2 && age >= Duration::from_millis(10) {
            Self::Urgent
        } else if burst || waiting >= 8 || age >= Duration::from_millis(4) {
            Self::Normal
        } else {
            Self::None
        }
    }
}

/// The priority of worker `reader` for a read of `boost`, its own being
/// `base`. Where the processor is shared with the frame (not `large`) only
/// worker 0 goes above the title's threads, and only for a late read, and an
/// overflow worker (`burst`) reaches theirs only for one.
fn active_priority(base: i32, burst: bool, boost: ReadBoost, large: bool, reader: usize) -> i32 {
    if boost == ReadBoost::None || (burst && !large && boost == ReadBoost::Normal) {
        return base;
    }
    if !burst && (large && reader < 2 || reader == 0 && boost == ReadBoost::Urgent) {
        base.max(ABOVE_NORMAL)
    } else {
        base.max(NORMAL)
    }
}

/// A worker: runs the next read of the most deserving queue. An overflow
/// worker (`burst`) runs one only when [`Lanes::burst_needed`]. `reader`: its
/// number, for [`active_priority`].
fn work(scheduler: &'static Scheduler, burst: bool, reader: usize) {
    // Below the title's threads for its reads alone ([`level`]).
    let rest = level::holding();
    set_worker_priority(rest);
    let mut current = rest;
    let large = leonida_core::processors().map_or(4, |n| n.get()) > 16;
    let shielded = shield::on();
    let mut cores = ecores::Cores::new();
    // The reads taken with the last one, still to be run, and the bytes they share ([`together`]).
    let mut behind = VecDeque::new();
    let mut span = None;
    let mut lanes = scheduler.lock();
    loop {
        let Some(mut job) = behind.pop_front().or_else(|| lanes.start_for(burst, &scheduler.work)) else {
            if current != rest {
                // Not with the lanes held, and they are looked at again
                // before the wait: a submit meanwhile wakes nobody. Where the
                // system refuses, the worker waits at the priority it has.
                drop(lanes);
                set_worker_priority(rest);
                current = rest;
                lanes = scheduler.lock();
                continue;
            }
            lanes = scheduler.work.wait(lanes).unwrap_or_else(|e| e.into_inner());
            leonida_gpu::WatchedLock::Reads.taken();
            #[cfg(test)]
            level::tests::note(level::tests::At::Locked);
            continue;
        };
        if behind.is_empty() && span.is_none() && together::on() {
            let all = lanes.start_behind(&mut job);
            span = together::Span::of(&all);
            behind = all.into();
        }
        drop(lanes);
        let priority = if priorities() {
            let own = active_priority(BELOW_NORMAL, burst, job.boost, large, reader);
            if shielded && shield::covers(burst, reader, job.wanted) { shield::begin(own) } else { own }
        } else {
            BELOW_NORMAL
        };
        if priority != current && set_worker_priority(priority) {
            current = priority;
        }
        cores.begin();
        if burst {
            let n = BURST_RUNS.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 8 || n.is_power_of_two() {
                tracing::info!(reads = n, "dstorage: reads run by overflow workers so far (LEONIDA_DSTORAGE_BURST)");
            }
        }
        stats::started(job.queued);
        #[cfg(test)]
        level::tests::note(level::tests::At::Read);
        let result = serve(&job.request, job.into.as_ref(), span.as_ref());
        if behind.is_empty() {
            span = None;
        }
        // Its read is over: up again, before the first of the locks that the
        // title and the frame wait for, and until it has let go of the last.
        if current < rest && set_worker_priority(rest) {
            current = rest;
        }
        // Release source staging budget before synchronous mip landing so another
        // queued read can enter staging without waiting on GPU upload scheduling.
        if matches!(job.into, Some(Destination::Buffer(_))) && job.staging > 0 {
            let mut lanes = scheduler.lock();
            lanes.release_staging(&mut job);
            if std::mem::take(&mut lanes.starved) {
                scheduler.work.notify_all();
            }
        }
        // A read into a mip handle's transient buffer: its bytes are in
        // (or failed), and the buffer it completes is detiled and its copy
        // queued here, before the status entry after it is written
        // (`Lanes::finish`): a view the title writes after the status never
        // names a level whose copy is not queued. Its hold on the buffer's
        // memory goes with it.
        if let Some(into @ Destination::Buffer(_)) = job.into.take() {
            #[cfg(test)]
            level::tests::note(level::tests::At::Landed);
            leonida_gpu::mips::landed(into, result.is_ok());
        }
        stats::finished(&job.request, *result.as_ref().unwrap_or(&Served::Failed));
        // Release the file handle before taking the scheduler lock and before
        // `Lanes::finish` publishes status completion.
        job.request.release_file();
        shield::end();
        cores.end();
        lanes = scheduler.lock();
        let freed = lanes.finish(&job, result.map(drop));
        if wakes_starved(freed, exact_wake()) && std::mem::take(&mut lanes.starved) {
            scheduler.work.notify_all();
        }
        if lanes.finished_waiters > 0 {
            scheduler.finished.notify_all();
        }
        if let Some((past, batches)) = lanes.batches.due(Instant::now()) {
            let ring_order = lanes.ring_order;
            drop(lanes);
            batches.say(past, ring_order);
            shield::say(past);
            ecores::say(past);
            together::say(past);
            lanes = scheduler.lock();
        }
    }
}

impl Lanes {
    /// [`Lanes::start`] for a primary worker; for an overflow one (`burst`)
    /// only when [`Lanes::burst_needed`]. Declining for a light load marks
    /// no staging starved and counts no refusal. A primary that takes the
    /// last idle one wakes the sleeping overflow workers if that makes them
    /// needed (an urgent read now waits behind busy primaries).
    /// Adapted from skuza-oss/vodka v0.7.3, GPL-3.0-or-later.
    fn start_for(&mut self, burst: bool, work: &Condvar) -> Option<Job> {
        if burst && !self.burst_needed() {
            return None;
        }
        let mut job = self.start()?;
        job.burst = burst;
        if burst && priorities() && job.boost == ReadBoost::None {
            job.boost = ReadBoost::Normal;
        }
        if !burst {
            self.busy_primaries += 1;
            if self.busy_primaries == self.primary_workers && self.burst_needed() {
                work.notify_all();
            }
        }
        Some(job)
    }

    /// Whether an overflow worker helps: queued reads at the threshold, or
    /// a High or Realtime read (class 2 or 3) waiting while every primary
    /// is busy. Never without an overflow worker started.
    fn burst_needed(&self) -> bool {
        let Some(threshold) = self.burst_threshold else { return false };
        let busy = self.busy_primaries >= self.primary_workers;
        let mut waiting = 0;
        self.lanes.values().any(|lane| {
            waiting += lane.reads.len();
            waiting >= threshold || (busy && lane.class >= 2 && !lane.reads.is_empty())
        })
    }

    /// The real-time lane whose batch the title has waited for longest, if it
    /// has for [`WAITED_US`] and few of the batch's reads are left to start
    /// ([`WAITED_TAIL`]): a frame may stand at it. Only the first batch of a
    /// lane is looked at, and only its next read can start.
    fn waited_for(&self, fits: impl Fn(u64) -> bool, now: impl FnOnce() -> u64) -> Option<u64> {
        let waited = self.lanes.iter().filter(|(_, lane)| lane.class == REAL_TIME).filter_map(|(&id, lane)| {
            let (seq, request, ..) = lane.reads.front()?;
            let (end, status) = lane.statuses.front()?;
            let few = lane.reads.get(WAITED_TAIL).is_none_or(|read| read.0 >= *end);
            (seq < end && few && fits(staging_bytes(request))).then_some((status.waited_since()?, *seq, id))
        });
        let (since, _, id) = waited.min()?;
        (now().saturating_sub(since) >= WAITED_US).then_some(id)
    }

    /// The real-time lane other than `turn`, whose turn it is, that the title
    /// has waited for longest, whatever is left of its batch. In the order of
    /// their submission the title asks for the oldest batch of its ring alone,
    /// and that one has its turn or no read left to start: another it asks for
    /// is one it stopped for ([`realtime`]).
    fn asked_for(&self, turn: u64, fits: impl Fn(u64) -> bool) -> Option<u64> {
        let asked = self.lanes.iter().filter(|&(&id, lane)| lane.class == REAL_TIME && id != turn).filter_map(|(&id, lane)| {
            let (seq, request, ..) = lane.reads.front()?;
            let (end, status) = lane.statuses.front()?;
            (seq < end && fits(staging_bytes(request))).then_some((status.waited_since()?, *seq, id))
        });
        asked.min().map(|(.., id)| id)
    }

    /// Starts the next read of the class with the least virtual time, from
    /// its lane that has started the fewest bytes (of the real-time ones with
    /// [`realtime::ring_order`], the one submitted first), if the staging buffer
    /// has room for it (or nothing else holds any). If the winning lane's
    /// front request exceeds remaining staging, allows up to `MAX_HOL_BYPASS`
    /// smaller front requests from other lanes to bypass, then pauses bypasses
    /// until in-flight staging drains enough for the blocked winner (or
    /// `staged == 0` for oversized requests). Where it is a real-time lane's
    /// turn, one the title waits for may go before it ([`Lanes::asked_for`],
    /// [`Lanes::waited_for`] without that order).
    fn start(&mut self) -> Option<Job> {
        self.start_at(clock_us)
    }

    fn start_at(&mut self, now: impl FnOnce() -> u64) -> Option<Job> {
        if let Some(blocked) = self.blocked {
            let still_front = self
                .lanes
                .get(&blocked.lane)
                .and_then(|l| l.reads.front())
                .is_some_and(|(seq, ..)| *seq == blocked.seq);
            if !still_front {
                self.blocked = None;
            }
        }

        let clock = self.clock;
        let staged = self.staged;
        let staging = self.staging;
        let ring_order = self.ring_order;
        let key = |l: &Lane, seq: u64| {
            (clock[l.class], l.class, if ring_order && l.class == REAL_TIME { 0 } else { l.clock }, seq)
        };
        let fits = |bytes: u64| staged == 0 || staged.saturating_add(bytes) <= staging;

        let (_, winner_id, winner_seq, winner_staging) = self
            .lanes
            .iter()
            .filter_map(|(&id, l)| {
                let (seq, req, _, _) = l.reads.front()?;
                Some((key(l, *seq), id, *seq, staging_bytes(req)))
            })
            .min_by_key(|&(k, _, _, _)| k)?;

        // The clock of the lane whose turn it was, where another went.
        let mut turn = None;
        let id = if fits(winner_staging) {
            if self.blocked.is_some_and(|b| b.seq == winner_seq) {
                self.blocked = None;
            }
            let mut id = winner_id;
            if (self.waited_first || ring_order) && self.lanes[&winner_id].class == REAL_TIME {
                // (None goes before one that others went before for want of room.)
                let may = self.blocked.is_none() && self.waited_in_a_row < WAITED_IN_A_ROW;
                let waited = if !may {
                    None
                } else if ring_order {
                    self.asked_for(winner_id, fits)
                } else {
                    self.waited_for(fits, now)
                };
                if let Some(waited) = waited.filter(|&waited| waited != winner_id) {
                    turn = Some(self.lanes[&winner_id].clock);
                    self.waited_in_a_row += 1;
                    if !ring_order {
                        went_first();
                    }
                    id = waited;
                } else {
                    self.waited_in_a_row = 0;
                }
            }
            id
        } else {
            // Preserve accumulated bypasses if another blocked leader takes
            // over while `staged > 0` so alternating leaders cannot starve.
            let bypasses = self.blocked.map_or(0, |b| b.bypasses);
            if self.blocked.is_none_or(|b| b.seq != winner_seq) {
                self.blocked = Some(BlockedWinner {
                    lane: winner_id,
                    seq: winner_seq,
                    bypasses,
                });
            }
            if bypasses >= MAX_HOL_BYPASS {
                self.starved = true;
                stats::refused();
                return None;
            }
            let Some(bypass_id) = self
                .lanes
                .iter()
                .filter_map(|(&id, l)| {
                    let (seq, req, _, _) = l.reads.front()?;
                    fits(staging_bytes(req)).then_some((key(l, *seq), id))
                })
                .min_by_key(|&(k, _)| k)
                .map(|(_, id)| id)
            else {
                self.starved = true;
                stats::refused();
                return None;
            };
            if let Some(blocked) = &mut self.blocked {
                blocked.bypasses += 1;
            }
            bypass_id
        };
        self.begin(id, turn)
    }

    /// Starts the first read of lane `id`; `turn`: the clock of the lane whose
    /// turn it was, where that is another.
    fn begin(&mut self, id: u64, turn: Option<u64>) -> Option<Job> {
        let waiting = if priorities() { self.lanes.values().map(|l| l.reads.len()).sum() } else { 0 };
        let lane = self.lanes.get_mut(&id)?;
        let class = lane.class;
        let (seq, request, queued, into) = lane.reads.pop_front()?;
        let staging = staging_bytes(&request);
        lane.running.insert(seq, title_range(&request, into.as_ref()));
        self.staged += staging;
        let size = u64::from(request.destination_size.max(request.source_size)).max(1);
        if class == REAL_TIME {
            self.batches.started(size, turn.is_some());
        }
        self.now = self.clock[class];
        self.clock[class] += size * COST[class];
        // (A lane that comes starts from the time of the one whose turn it was.)
        self.lane_now[class] = turn.unwrap_or(lane.clock);
        lane.clock += size;
        let age = if priorities() { queued.at.elapsed() } else { Duration::ZERO };
        let wanted = class >= HIGH || age >= shield::WAITED || matches!(into, Some(Destination::Buffer(_)));
        self.say_oldest();
        Some(Job {
            lane: id,
            seq,
            burst: false,
            more: false,
            request,
            into,
            staging,
            queued: queued.stamp,
            boost: if priorities() { ReadBoost::for_read(false, waiting, class, age) } else { ReadBoost::None },
            wanted,
        })
    }

    fn release_staging(&mut self, job: &mut Job) {
        self.staged -= std::mem::take(&mut job.staging);
    }

    /// Ends `job`'s run; whether it gave staging back (only then can a
    /// worker refused for staging take a read now, [`wakes_starved`]).
    fn finish(&mut self, job: &Job, result: Result<(), HRESULT>) -> bool {
        if !job.burst && !job.more {
            self.busy_primaries = self.busy_primaries.saturating_sub(1);
        }
        self.staged -= job.staging;
        if let Some(lane) = self.lanes.get_mut(&job.lane) {
            if let Some(dest) = lane.running.remove(&job.seq) { self.destinations.remove(dest); }
            if let Err(hr) = result {
                lane.failures.insert(job.seq, hr);
            }
            lane.flush(Some(&mut self.batches));
        }
        job.staging != 0
    }

    /// Puts what waits ahead of queue `id`'s lane ([`Ahead`]) into it, behind
    /// what it has; what a closed lane does not take, for the caller to drop
    /// ([`drop_unrun`]) once the lanes are let go.
    fn take_ahead(&mut self, id: u64, ahead: &mut Ahead) -> Vec<Command> {
        match self.lanes.get_mut(&id).filter(|l| !l.closed) {
            Some(lane) => {
                lane.unsubmitted.append(&mut ahead.commands);
                Vec::new()
            }
            None => std::mem::take(&mut ahead.commands),
        }
    }

    /// The commands queue `id` takes before it is full ([`queue`]).
    fn room(&self, id: u64) -> usize {
        self.lanes.get(&id).filter(|l| !l.closed).map_or(0, |l| (l.capacity.max(2) - 1).saturating_sub(l.entries()))
    }

    /// Moves a queue's enqueued commands to the workers (on the title's
    /// Submit, or because the queue fills).
    fn submit(&mut self, id: u64) {
        let Some(class) = self.lanes.get(&id).map(|l| l.class) else {
            return;
        };
        // A class that had nothing waiting starts from now, not from the
        // credit it left behind.
        if !self
            .lanes
            .values()
            .any(|l| l.class == class && !l.reads.is_empty())
        {
            self.clock[class] = self.clock[class].max(self.now);
        }
        let Some(lane) = self.lanes.get_mut(&id) else {
            return;
        };
        if lane.reads.is_empty() {
            lane.clock = lane.clock.max(self.lane_now[class]);
        }
        let now = Stamp::now();
        let at = Instant::now();
        let at_us = if class == REAL_TIME { clock_us() } else { 0 };
        for command in lane.unsubmitted.drain(..) {
            let seq = self.next_seq;
            self.next_seq += 1;
            match command {
                Command::Read(request, into) => {
                    lane.reads.push_back((seq, request, Submission { stamp: now, at }, into));
                }
                Command::Status(mut status) => {
                    status.submitted = now;
                    status.at_us = at_us;
                    lane.statuses.push_back((seq, status));
                }
            }
        }
        lane.flush(None);
        stats::depth(self.lanes.values().map(|l| l.reads.len()).sum());
        self.say_oldest();
    }

    /// How long the oldest read has waited, for who asked to have it kept ([`oldest`]).
    fn say_oldest(&self) {
        oldest::publish(|| self.lanes.values().filter_map(|l| l.reads.front()).map(|(_, _, queued, _)| queued.at).min());
    }
}

impl Lane {
    fn new(priority: i8, capacity: u16) -> Lane {
        Lane {
            class: priority.clamp(-1, 2).wrapping_add(1) as usize,
            capacity: usize::from(capacity),
            clock: 0,
            unsubmitted: Vec::new(),
            reads: VecDeque::new(),
            statuses: VecDeque::new(),
            running: BTreeMap::new(),
            failures: BTreeMap::new(),
            closed: false,
        }
    }

    /// Requests and status entries held, submitted or not.
    fn entries(&self) -> usize {
        self.unsubmitted.len() + self.reads.len() + self.statuses.len() + self.running.len()
    }

    /// Writes the status entries whose earlier reads have all finished: a
    /// real-time batch each, counted in `batches`, where a read's end does it.
    fn flush(&mut self, mut batches: Option<&mut realtime::Batches>) {
        if self.statuses.is_empty() {
            return;
        }
        // Writing statuses moves neither read front: the earliest read not
        // finished is the same for the whole run (reads of a lane start in
        // order, so a running one is before every queued one).
        let first_read = self.running.first_key_value().map(|r| *r.0).or_else(|| self.reads.front().map(|r| r.0));
        while let Some(&(seq, _)) = self.statuses.front() {
            if first_read.is_some_and(|s| s < seq) {
                return;
            }
            let Some((_, status)) = self.statuses.pop_front() else {
                return;
            };
            // The first failure of a read before this status, if any; the
            // later ones stay for the statuses after it. No split (and no
            // new map) when no read before it failed.
            let first = self.failures.first_key_value().and_then(|(&s, &hr)| (s < seq).then_some(hr));
            if first.is_some() {
                self.failures = self.failures.split_off(&seq);
            }
            if let Some(batches) = batches.as_mut().filter(|_| self.class == REAL_TIME) {
                batches.ended(clock_us(), status.at_us, status.waited_since());
            }
            status
                .entry()
                .store(first.unwrap_or(S_OK), Ordering::Release);
            stats::status_written(status.submitted);
        }
    }
}

/// Staging bytes a request holds while it runs: what it buffers between
/// the file and the destination. Plain file reads have a bounce buffer too;
/// zlib before BCPack also holds the inflated source alongside the input.
fn staging_bytes(request: &Request) -> u64 {
    let file = request.options & MEMORY_SOURCE == 0;
    let two_stages = request.options & ZLIB != 0 && request.options & BCPACK != 0;
    u64::from(file) * u64::from(request.source_size)
        + u64::from(two_stages) * u64::from(request.intermediate_size)
}

/// Notifies `leonida_gpu::mips` that an unrun read's transient mip buffer failed
/// so its buffer and open mip-change counter are released. Must be called
/// without holding the scheduler lock.
fn drop_unrun(command: Command) {
    if let Command::Read(_, Some(into)) = command {
        leonida_gpu::mips::landed(into, false);
    }
}

/// Ends a queue: what was not started is dropped, and this waits for the
/// reads already running (they write title memory).
fn close_lane(id: u64) {
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut dropped = Vec::new();
    let mut dropped_requests = Vec::new();
    let mut lanes = scheduler.lock();
    let Lanes { lanes: queues, destinations, .. } = &mut *lanes;
    let Some(lane) = queues.get_mut(&id) else {
        return;
    };
    lane.closed = true;
    for command in lane.unsubmitted.drain(..) {
        if let Command::Read(r, into) = command {
            destinations.remove(title_range(&r, into.as_ref()));
            dropped_requests.push(r);
            if let Some(into) = into {
                dropped.push(into);
            }
        }
    }
    for (_, r, _, into) in lane.reads.drain(..) {
        destinations.remove(title_range(&r, into.as_ref()));
        dropped_requests.push(r);
        if let Some(into) = into {
            dropped.push(into);
        }
    }
    lane.statuses.clear(); // releases their arrays
    while lanes.lanes.get(&id).is_some_and(|l| !l.running.is_empty()) {
        lanes.finished_waiters += 1;
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
        leonida_gpu::WatchedLock::Reads.taken();
        lanes.finished_waiters -= 1;
    }
    lanes.lanes.remove(&id);
    lanes.say_oldest();
    if lanes.finished_waiters > 0 {
        scheduler.finished.notify_all();
    }
    drop(lanes);
    drop(dropped_requests);
    for into in dropped {
        leonida_gpu::mips::landed(into, false);
    }
}

/// A read request as the title builds it, 0x48 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Request {
    options: u64,
    /// An address, or with `PAGE_DESTINATION` an array of 64 KiB page
    /// numbers (such a request fails, [`execute`]).
    destination: *mut c_void,
    /// With `PAGE_DESTINATION`, the low 16 bits are where in the first page
    /// the destination starts.
    _page_offset: u64,
    destination_size: u32,
    /// Our file object, or with `MEMORY_SOURCE` an address.
    source: *const c_void,
    offset: u64,
    source_size: u32,
    /// Compressed size between two decompression stages; unused here.
    intermediate_size: u32,
    /// Matched by cancellation; the title leaves it 0.
    tag: u64,
    name: *const c_char,
}

impl Request {
    /// The range of title memory the read writes, if it names it by address
    /// (not with `PAGE_DESTINATION`).
    fn address_destination(&self) -> Option<(usize, usize)> {
        (self.options & PAGE_DESTINATION == 0).then_some((self.destination as usize, self.destination_size as usize))
    }

    /// Our file object for a file-backed request (`None` for memory sources,
    /// unsupported options that never dereference `source`, or null).
    fn file_source(&self) -> Option<*mut Instance<File>> {
        (self.options & !(ZLIB | BCPACK) == 0 && !self.source.is_null())
            .then(|| self.source.cast_mut().cast())
    }
}

/// A queued read request, holding a reference on its file source (if any) so
/// releasing an `IDStorageFile` after enqueueing cannot free it while the
/// request is still queued or running.
struct QueuedRequest {
    request: Request,
}

impl QueuedRequest {
    fn new(request: Request) -> Self {
        if let Some(file) = request.file_source() {
            add_ref_instance(file);
        }
        Self { request }
    }

    /// Releases the held file reference early (outside the scheduler lock and
    /// before status completion is published).
    fn release_file(&mut self) {
        if let Some(file) = self.request.file_source() {
            self.request.source = std::ptr::null();
            release(file);
        }
    }
}

impl Drop for QueuedRequest {
    fn drop(&mut self) {
        self.release_file();
    }
}

impl std::ops::Deref for QueuedRequest {
    type Target = Request;

    fn deref(&self) -> &Request {
        &self.request
    }
}

/// The range of title memory a read of `request` writes, for
/// [`destination_in_flight`]: none into a mip handle's buffer (`into`), memory of
/// the layer's own that no block of the title's lies in.
fn title_range(request: &Request, into: Option<&Destination>) -> Option<(usize, usize)> {
    if matches!(into, Some(Destination::Buffer(_))) { None } else { request.address_destination() }
}

/// Whether a read the layer serves, enqueued and not finished or dropped,
/// writes title memory in `[at, at + len)` by address: the streaming
/// allocator's question before it hands a released block out again
/// (`leonida_gpu::pager` `install`).
pub fn destination_in_flight(at: usize, len: usize) -> bool {
    let Some(scheduler) = scheduler() else {
        return false;
    };
    scheduler.lock().destinations.meets(at, len)
}

// Request options.
/// Inflate zlib (RFC 1950) data.
const ZLIB: u64 = 1;
/// Bits 1-4: decode BCPack data of this BC format number (0: none).
const BCPACK: u64 = 0xf << 1;
/// The destination is physical pages: the title's streaming pager's pool
/// named its pages so, and it does not run (`leonida_gpu::pager`), so every
/// read names its destination by address. A request with it fails, said
/// once ([`execute`]).
const PAGE_DESTINATION: u64 = 1 << 21;
const MEMORY_SOURCE: u64 = 1 << 22;
// Bits 5-20 select a further transform, bit 23 a source in physical pages;
// The title's packages need neither, so requests with them fail.

enum Command {
    /// A read, with where its address destination lies, asked at its
    /// enqueue (`leonida_gpu::mips::destination`; none for page
    /// destinations): from then on the request names that memory, and one
    /// in a mip handle's transient buffer holds the buffer's memory until
    /// the request has run (`leonida_gpu::mips::landed`) or is dropped
    /// unrun (a queue closed).
    Read(QueuedRequest, Option<Destination>),
    Status(Status),
}


/// A status entry to write, holding a reference on its array.
struct Status {
    array: Array,
    index: u32,
    /// When the title submitted it, and on the clock of its questions
    /// ([`clock_us`]) where its queue is a real-time one.
    submitted: Stamp,
    at_us: u64,
}

impl Drop for Status {
    fn drop(&mut self) {
        release(self.array);
    }
}

impl Status {
    fn entry(&self) -> &AtomicI32 {
        // SAFETY: we hold a reference; the index was checked when enqueued.
        &unsafe { &*self.array }.state.entries[self.index as usize]
    }

    /// Since when the title has waited for it ([`StatusArray::waits`]).
    fn waited_since(&self) -> Option<u64> {
        // SAFETY: as above.
        let wait = unsafe { &*self.array }.state.waits.get(self.index as usize)?.load(Ordering::Relaxed);
        (wait != 0 && wait & 1 == 0).then_some(wait >> 1)
    }
}

extern "system" fn enqueue_request(this: QueueRef, request: *const Request) {
    // SAFETY: the title passes its request (null tolerated).
    let Some(&request) = (unsafe { request.as_ref() }) else {
        return;
    };
    let into = request
        .address_destination()
        .map(|(at, len)| leonida_gpu::mips::destination(at, len));
    queue(this, Command::Read(QueuedRequest::new(request), into));
}

extern "system" fn enqueue_status(this: QueueRef, array: Array, index: u32) {
    // SAFETY: the title passes an array we created (null tolerated).
    let Some(state) = (unsafe { array.as_ref() }).map(|a| &a.state) else {
        return;
    };
    if !state.begin(index as usize) {
        tracing::warn!(index, "dstorage: status entry out of range");
        return;
    }
    add_ref_instance(array);
    queue(
        this,
        Command::Status(Status {
            array,
            index,
            submitted: Stamp::now(),
            at_us: 0,
        }),
    );
}

/// Adds a command to the queue; blocks while the queue is full. A queue's
/// requests start at the title's Submit and not before.
///
/// The title fills a batch of up to 4,095 requests into a queue of 4,159
/// (`g_xmem_stream_batch_request_limit` 4095, set by sub_1428CB7D0; the
/// queue line in the log says its capacity) and only at its own Submit
/// (`xmem_pager_submit_vfn` 0x1400E88F0) makes their destinations: first
/// `xmem_pager_flush` 0x140F2C470 maps the batch's pages in its CPU window
/// (`XMemMapPhysicalPagesScatter`) and its GPU window (the page-mapping
/// copies) and writes each mapped page's physical frame into
/// `g_xmem_pager_page_frames` (`xmem_pager_set_page_frame` 0x1455AA6A0,
/// called only there), the array a page-destination request names; then
/// it enqueues the status entry and submits. A request started before
/// that reads the page array of the last mapping of those pages (no code
/// clears an entry when a page is unmapped: `xmem_pager_take_page_frame`
/// 0x14221BA60 leaves it) or zeros (`filled`), and an address destination
/// in the CPU window is written before its pages are mapped there: the
/// bytes go to the pages of the range's previous owner, and the pages the
/// title's resource gets keep what they held. The title sees the request
/// complete all the same and places the resource.
///
/// A queue submits on its own only when it is full and the title could
/// otherwise wait for room forever (never with the title's batches, which
/// fit).
///
/// A read into a mip handle's buffer waits ahead of the lane while there is
/// room ([`Ahead`]): any other command, and the submit, put it into the lane
/// first, so the queue's order is the title's.
fn queue(this: QueueRef, command: Command) {
    // SAFETY: a queue we created and the title still holds.
    let state = &unsafe { &*this }.state;
    let id = state.id;
    let mut ahead = state.ahead();
    if matches!(command, Command::Read(_, Some(Destination::Buffer(_)))) && ahead.commands.len() < ahead.room {
        ahead.commands.push(command);
        return;
    }
    let Some(scheduler) = scheduler() else {
        drop_unrun(command);
        return;
    };
    let mut lanes = scheduler.lock();
    let unrun = lanes.take_ahead(id, &mut ahead);
    loop {
        let Some(lane) = lanes.lanes.get(&id).filter(|l| !l.closed) else {
            drop(lanes);
            unrun.into_iter().for_each(drop_unrun);
            drop_unrun(command);
            return; // closed: dropped (a status releases its array; mip reads land failed)
        };
        // One slot stays free, as the console's count of empty slots says.
        if lane.entries() + 1 < lane.capacity.max(2) {
            break;
        }
        // Full with commands the title has not submitted: nothing would
        // ever make room. They go now.
        if !lane.unsubmitted.is_empty() {
            lanes.submit(id);
            scheduler.work.notify_all();
            continue;
        }
        lanes.finished_waiters += 1;
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
        leonida_gpu::WatchedLock::Reads.taken();
        lanes.finished_waiters -= 1;
    }
    let Lanes { lanes: queues, destinations, .. } = &mut *lanes;
    let Some(lane) = queues.get_mut(&id) else {
        drop(lanes);
        drop_unrun(command);
        return;
    };
    if let Command::Read(r, into) = &command { destinations.add(title_range(r, into.as_ref())); }
    lane.unsubmitted.push(command);
    ahead.room = lanes.room(id);
}

extern "system" fn submit(this: QueueRef) {
    let _zone = leonida_tracy::zone!("dstorage: the title submits");
    // SAFETY: as above.
    let state = &unsafe { &*this }.state;
    let id = state.id;
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut ahead = state.ahead();
    let mut lanes = scheduler.lock();
    let unrun = lanes.take_ahead(id, &mut ahead);
    let pending = lanes.lanes.get(&id).map_or(0, |l| l.unsubmitted.len());
    tracing::trace!(commands = pending, "dstorage: submit");
    lanes.submit(id);
    ahead.room = lanes.room(id);
    // The lanes are let go first: a worker woken takes them at once, and this
    // thread has no waiter to wake at its unlock.
    drop(lanes);
    scheduler.work.notify_all();
    unrun.into_iter().for_each(drop_unrun);
}

/// Ends the queue whatever its reference count: what was not started never
/// completes, and this returns once the reads already running have
/// finished. The title calls this, not `Release`.
extern "system" fn close(this: QueueRef) {
    // SAFETY: as above.
    unsafe { &*this }.state.close();
}

/// A short actionable hint for common source-data failures.
fn failure_hint(hr: HRESULT) -> Option<&'static str> {
    match hr {
        INVALID_DATA => Some(
            "the compressed source was rejected as invalid; if this repeats for one title, verify its game files",
        ),
        END_OF_FILE => Some(
            "the requested range extends past the source length; check the request offset and file size",
        ),
        _ => None,
    }
}

/// Says why a request failed; its result.
fn fail(request: &Request, hr: HRESULT, why: &str) -> HRESULT {
    tracing::warn!(
        options = format_args!("{:#x}", request.options),
        offset = request.offset,
        source_size = request.source_size,
        destination_size = request.destination_size,
        intermediate_size = request.intermediate_size,
        tag = request.tag,
        name = text(request.name),
        hr = format_args!("{:#010x}", hr as u32),
        hint = ?failure_hint(hr),
        "dstorage: request failed: {why}"
    );
    hr
}

/// Reads, inflates and/or unpacks, and writes one request; how it was
/// served. `span`: what it shares with the reads started with it.
fn execute(request: &Request, into: Option<&Destination>, span: Option<&together::Span>) -> Result<Served, HRESULT> {
    let _zone = leonida_tracy::zone!("dstorage: request", "{} B", request.destination_size);
    let options = request.options;
    let fail = |hr: HRESULT, why: &str| fail(request, hr, why);
    if options & PAGE_DESTINATION != 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                options = format_args!("{options:#x}"),
                destination_size = request.destination_size,
                name = text(request.name),
                "dstorage: requests that name their destination by physical pages are not supported: they fail \
                 with their destinations unwritten"
            );
        });
        return Err(E_NOTIMPL);
    }
    if options & !(ZLIB | BCPACK | MEMORY_SOURCE) != 0 {
        return Err(fail(E_NOTIMPL, "unsupported options"));
    }
    if request.source.is_null() || request.destination.is_null() {
        return Err(fail(E_INVALIDARG, "no source or destination"));
    }
    let bc = ((options & BCPACK) >> 1) as u8;
    let size = request.destination_size as usize;
    if options & (ZLIB | BCPACK) == 0 {
        if request.source_size > request.destination_size {
            return Err(fail(E_INVALIDARG, "source larger than destination"));
        }
        let size = request.source_size as usize;
        if !matches!(into, Some(Destination::Title | Destination::Buffer(_))) {
            return Err(fail(E_INVALIDARG, "copying"));
        }
        // A file read into a title address is the kernel's write, and the
        // kernel does not fault into the GPU side's guard: a block guarded
        // again between `kernel_write_begins` and the read (the guard over all
        // the views of a page protects other views from other threads) made
        // the read fail with ERROR_INVALID_USER_BUFFER, and the title stops
        // at the failed request (runs amd-C and amd-C2, seconds after the
        // world's first frame). It is read beside and copied in: our copy
        // faults into the guard like the title's own writes.
        // A file read into a mip handle's buffer is not a title write: the
        // buffer is the layer's own, unguarded memory, held until it lands.
        // It is read straight into it, with no copy beside: a read that fails
        // part way may leave some of its bytes there, and the request fails,
        // which fails the whole buffer at its landing (`leonida_gpu::mips`
        // `landed`): nothing of it is detiled or uploaded. Adapted from a
        // GPL-3.0 port (see docs/credits.md).
        if options & MEMORY_SOURCE == 0 && matches!(into, Some(Destination::Buffer(_))) {
            return into_destination(request, into, size, |out| {
                read_into(request, out, span).map_err(|hr| fail(hr, "reading the plain source"))?;
                Ok(size)
            })
            .map(|()| Served::Plain);
        }
        // Opening title pages before file I/O leaves them exposed throughout
        // the disk wait, and reports a write even if no bytes could be read.
        let bytes = if options & MEMORY_SOURCE == 0 {
            let mut data = vec![0; size];
            read_into(request, &mut data, span).map_err(|hr| fail(hr, "reading the plain source"))?;
            Some(data)
        } else { None };
        return stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                if let Some(data) = &bytes { out.copy_from_slice(data); }
                else { read_into(request, out, None)?; }
                Ok(size)
            })
        })
        .map(|()| Served::Plain)
        .map_err(|hr| fail(hr, "copying"));
    }
    // Plain zlib kept in memory, or decoded apart so that it can be tried
    // again (`inflate_cache`; neither by default).
    let miss = match inflate_cache::lookup(request) {
        inflate_cache::Lookup::Hit(bytes) => {
            let entry = inflate_cache::Entry::Decoded(bytes);
            return write_decoded(request, into, None, |out| entry.fill(request, out));
        }
        inflate_cache::Lookup::Miss(miss) => Some(miss),
        inflate_cache::Lookup::Direct => None,
    };
    let tables = if bc != 0 { Some(bcpack_tables()?) } else { None };
    // The store: a BCPack request from a file it holds is written from
    // there, through the same destination path as a decode.
    let wanted = store::wanted(request, file_id(request));
    let stored = wanted.as_ref().and_then(|w| stats::timed(Phase::Store, || w.get()));
    if let (Some(wanted), Some(stored)) = (&wanted, stored) {
        let bytes = stored.bytes();
        if store::check() {
            let mut decoded = vec![0; size];
            let n = unpacked_source(request, bc, None)
                .and_then(|source| unpack(request, bc, tables, &source, &mut decoded))
                .ok();
            wanted.checked(request, bytes, n.map(|n| &decoded[..n]));
        }
        let n = bytes.len().min(size);
        stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                out[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            })
        })?;
        if let Some(miss) = miss {
            miss.remember_stored(bytes);
        }
        return Ok(Served::Stored);
    }
    let source = unpacked_source(request, bc, span)?;
    if let Some(miss) = miss {
        let entry = miss.serve(request, source)?;
        return write_decoded(request, into, wanted, |out| entry.fill(request, out));
    }
    write_decoded(request, into, wanted, |out| unpack(request, bc, tables, &source, out))
}

/// Writes a request's decoded bytes (`fill`) to its destination, and keeps
/// them for the store if it wants them.
fn write_decoded(
    request: &Request,
    into: Option<&Destination>,
    wanted: Option<store::Wanted<'_>>,
    fill: impl FnOnce(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<Served, HRESULT> {
    let size = request.destination_size as usize;
    let mut kept = None;
    stats::timed(Phase::Write, || {
        into_destination(request, into, size, |out| {
            let n = fill(out)?;
            if let Some(wanted) = &wanted {
                kept = stats::timed(Phase::Store, || wanted.keep(&out[..n]));
            }
            Ok(n)
        })
    })?;
    if let (Some(wanted), Some(kept)) = (wanted, kept) {
        wanted.put(kept);
    }
    tracing::trace!(
        options = format_args!("{:#x}", request.options),
        offset = request.offset,
        size,
        "dstorage: request done"
    );
    Ok(Served::Decoded)
}

/// The store's name for a request's file (none for a memory source).
fn file_id(request: &Request) -> Option<&store::FileId> {
    if request.options & MEMORY_SOURCE != 0 {
        return None;
    }
    // SAFETY: a file object we created; `QueuedRequest` holds a reference on
    // it until the request finishes.
    unsafe { &*request.source.cast::<Instance<File>>() }
        .state
        .id
        .as_ref()
}

/// A request's source: the title's memory, or a buffer it was read into.
enum SourceBytes<'a> {
    Memory(&'a [u8]),
    Buffered(Scratch),
}

impl std::ops::Deref for SourceBytes<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Memory(bytes) => bytes,
            Self::Buffered(buffer) => buffer,
        }
    }
}

/// A compressed request's source as the last stage takes it: read, and
/// with zlib before BCPack (the console's order) inflated.
fn unpacked_source<'a>(request: &'a Request, bc: u8, span: Option<&'a together::Span>) -> Result<SourceBytes<'a>, HRESULT> {
    let source = read_source(request, span).map_err(|hr| fail(request, hr, "reading the source"))?;
    if bc != 0 && request.options & ZLIB != 0 {
        let mut packed = Scratch::intermediate(request.intermediate_size as usize)
            .map_err(|_| fail(request, E_OUTOFMEMORY, "allocating the first stage's output"))?;
        let n = inflate(&source, &mut packed).map_err(|hr| fail(request, hr, "zlib"))?;
        packed.truncate(n);
        return Ok(SourceBytes::Buffered(packed));
    }
    Ok(source)
}

/// The last stage into `out` (the destination's size): BCPack with
/// `tables`, else zlib. Returns the bytes it produced.
fn unpack(request: &Request, bc: u8, tables: Option<&Tables>, source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    match tables {
        Some(tables) => stats::timed(Phase::Unpack, || bcpack_fast::decode(bc, source, out, tables, fast_bcpack()))
            .map(|served| {
                count_bcpack(served);
                out.len()
            })
            .map_err(|e| fail(request, INVALID_DATA, &e.to_string())),
        None => {
            let n = inflate(source, out).map_err(|hr| fail(request, hr, "zlib"))?;
            paint::correct(source.len(), &mut out[..n]);
            Ok(n)
        }
    }
}

/// Inflates a zlib stream into `out`, returning the bytes written. A stream
/// that ends short of `out` passes: the title's chunks fill it exactly, and
/// nothing says that is required.
fn inflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    let _zone = leonida_tracy::zone!("dstorage: inflate");
    stats::timed(Phase::Inflate, || inflate_into(source, out))
}

fn inflate_into(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    if !libdeflate_on() {
        return inflate_zlib_rs(source, out);
    }
    if let Some(n) = inflate_libdeflate(source, out) {
        return Ok(n);
    }
    // libdeflate refused, maybe after writing part of `out`. zlib-rs writes
    // `out[..n]` again; past `n`, zeros where libdeflate may have written,
    // so a stream zlib-rs takes leaves no libdeflate bytes in the
    // destination (a title's memory, say).
    let result = inflate_zlib_rs(source, out);
    if let Ok(n) = result {
        out[n..].fill(0);
    }
    result
}

/// `LEONIDA_LIBDEFLATE`: `0`, `off`, `false` or `no` inflates every stream
/// with zlib-rs; anything else (or unset) tries libdeflate first. Read once.
fn libdeflate_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LEONIDA_LIBDEFLATE").map_or(true, |v| switch_on(&v));
        tracing::info!(on, "dstorage: zlib streams inflated by libdeflate (LEONIDA_LIBDEFLATE), by zlib-rs for those it refuses");
        on
    })
}

/// `LEONIDA_DSTORAGE_EXACT_WAKE` (on unless `0`, `off`, `false`, `no`):
/// a finished read wakes the workers refused for staging only when it gave
/// staging back. A read whose staging went back before its mip landed, or
/// a read that had none, frees nothing they wait for: waking them all made
/// each take the scheduler's lock to be refused again, while the flag that
/// says they wait stays set for the next read that does give some back.
fn exact_wake() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LEONIDA_DSTORAGE_EXACT_WAKE").map_or(true, |v| switch_on(&v));
        tracing::info!(on, "dstorage: workers refused for staging woken only by a read that gave staging back (LEONIDA_DSTORAGE_EXACT_WAKE)");
        on
    })
}

/// Whether a finished read wakes the workers refused for staging: it gave
/// staging back (`freed`), or the switch is off (any finished read did).
fn wakes_starved(freed: bool, exact: bool) -> bool {
    freed || !exact
}

/// A switch's value: `0`, `off`, `false` and `no` (any case) are off.
fn switch_on(v: &str) -> bool {
    !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
}

/// libdeflate inflates the whole zlib stream in one call into `out`, which
/// bounds its size: the request's destination (or BCPack's intermediate)
/// size, always known here. A stream that ends short of `out` passes, as
/// with zlib-rs. `None` (bad data, or a stream larger than `out`) sends the
/// stream to zlib-rs, which gives our result or our error, writing `out`
/// again from the start (see `inflate_into` for the bytes past its end).
fn inflate_libdeflate(source: &[u8], out: &mut [u8]) -> Option<usize> {
    thread_local! {
        static DECOMPRESSOR: std::cell::RefCell<Option<libdeflater::Decompressor>> =
            const { std::cell::RefCell::new(None) };
    }
    DECOMPRESSOR.with_borrow_mut(|d| d.get_or_insert_with(libdeflater::Decompressor::new).zlib_decompress(source, out).ok())
}

fn inflate_zlib_rs(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    inflate_zlib(source, out).map_err(|_| INVALID_DATA)
}

/// zlib-rs inflates `source` into `out`: the bytes written, or why not.
fn inflate_zlib(source: &[u8], out: &mut [u8]) -> Result<usize, &'static str> {
    thread_local! {
        static INFLATE: std::cell::RefCell<zlib_rs::Inflate> =
            std::cell::RefCell::new(zlib_rs::Inflate::new(true, 15));
    }
    INFLATE.with_borrow_mut(|state| {
        state.reset(true);
        // `Inflate::decompress` cannot distinguish a valid empty stream from
        // an insufficient buffer when `avail_out == 0`, so use a 1-byte scratch
        // destination and verify `written <= out_len` afterward.
        let out_len = out.len();
        let mut scratch = [0u8; 1];
        let dest = if out_len == 0 { &mut scratch[..] } else { out };
        let (mut in_pos, mut out_pos) = (0usize, 0usize);
        let status = loop {
            match state.decompress(
                &source[in_pos..],
                &mut dest[out_pos..],
                zlib_rs::InflateFlush::NoFlush,
            ) {
                Ok(zlib_rs::Status::StreamEnd) => break Ok(zlib_rs::Status::StreamEnd),
                Ok(zlib_rs::Status::Ok) => {
                    let next_in = state.total_in() as usize;
                    let next_out = state.total_out() as usize;
                    if next_in == in_pos && next_out == out_pos {
                        break Ok(zlib_rs::Status::BufError);
                    }
                    in_pos = next_in;
                    out_pos = next_out;
                }
                other => break other,
            }
        };
        let written = state.total_out() as usize;
        match status {
            Ok(zlib_rs::Status::StreamEnd) if written <= out_len => Ok(written),
            other => {
                tracing::debug!(?other, "dstorage: zlib stream");
                Err(state.error_message().unwrap_or(match other {
                    Ok(zlib_rs::Status::BufError) => "incomplete stream or insufficient output space",
                    Ok(zlib_rs::Status::StreamEnd) => "output exceeds destination",
                    Err(error) => error.as_str(),
                    _ => "zlib stream did not end",
                }))
            }
        }
    })
}

/// The BCPack format's constant tables, parsed once for the process. If
/// they do not parse every BCPack request fails: one warning, then debug.
fn bcpack_tables() -> Result<&'static Tables, HRESULT> {
    static TABLES: OnceLock<Result<Tables, String>> = OnceLock::new();
    static WARNED: AtomicBool = AtomicBool::new(false);
    match TABLES.get_or_init(load_bcpack_tables) {
        Ok(tables) => Ok(tables),
        Err(why) if !WARNED.swap(true, Ordering::Relaxed) => {
            tracing::warn!("dstorage: BCPack requests fail: {why}");
            Err(E_NOTIMPL)
        }
        Err(_) => {
            tracing::trace!("dstorage: BCPack request failed: no tables");
            Err(E_NOTIMPL)
        }
    }
}

/// The tables leonida ships with.
fn load_bcpack_tables() -> Result<Tables, String> {
    Tables::builtin().map_err(|e| format!("the built-in BCPack tables: {e}"))
}

/// Counts the streams our decoder took after fast-bcpack refused one (or
/// panicked): an INFO line for the first 8, then each power of two. The
/// streams ours would have refused among those the crate decoded are not
/// counted: telling them apart would decode every stream twice.
fn count_bcpack(served: bcpack_fast::Served) {
    static FALLBACKS: AtomicUsize = AtomicUsize::new(0);
    static PANICS: AtomicUsize = AtomicUsize::new(0);
    let (counter, what) = match served {
        bcpack_fast::Served::Fallback => (&FALLBACKS, "refused"),
        bcpack_fast::Served::Panicked => (&PANICS, "panicked on"),
        bcpack_fast::Served::Fast | bcpack_fast::Served::Ours => return,
    };
    let n = counter.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 8 || n.is_power_of_two() {
        tracing::info!(streams = n, "dstorage: BCPack streams fast-bcpack {what}, decoded by ours, so far (LEONIDA_FAST_BCPACK)");
    }
}

/// The fast-bcpack crate's tables, from the same file, when
/// `LEONIDA_FAST_BCPACK` lets it decode (see [`bcpack_fast`]); our decoder
/// takes every stream it refuses. Read once.
pub(super) fn fast_bcpack() -> Option<&'static Fast> {
    static FAST: OnceLock<Option<Fast>> = OnceLock::new();
    FAST.get_or_init(|| {
        if !bcpack_fast::enabled() {
            tracing::info!("dstorage: BCPack decoded by our decoder (LEONIDA_FAST_BCPACK off, or LEONIDA_BCPACK_OLD_BC7=1)");
            return None;
        }
        match Fast::builtin() {
            Ok(fast) => {
                tracing::info!("dstorage: BCPack decoded by fast-bcpack (LEONIDA_FAST_BCPACK), by ours for the streams it refuses");
                Some(fast)
            }
            Err(why) => {
                tracing::warn!("dstorage: fast-bcpack cannot read the built-in BCPack tables, our decoder takes every stream: {why}");
                None
            }
        }
    })
    .as_ref()
}

/// A compressed request's source: borrowed from memory or from what it shares
/// with others (`span`), or read from the file.
///
/// A range past the file's end fails before its buffer is made: the size is
/// the title's word, up to 4 GB.
fn read_source<'a>(request: &'a Request, span: Option<&'a together::Span>) -> Result<SourceBytes<'a>, HRESULT> {
    let _zone = leonida_tracy::zone!("dstorage: read the source");
    let size = request.source_size as usize;
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `size` bytes until completion.
        let bytes = unsafe { std::slice::from_raw_parts(request.source.cast(), size) };
        return Ok(SourceBytes::Memory(bytes));
    }
    // SAFETY: a file object we created; `QueuedRequest` holds a reference on
    // it until the request finishes.
    let length = unsafe { &*request.source.cast::<Instance<File>>() }.state.length;
    if length.is_some_and(|length| request.offset.checked_add(size as u64).is_none_or(|end| end > length)) {
        return Err(END_OF_FILE);
    }
    if let Some(bytes) = span.and_then(|span| stats::timed(Phase::Read, || span.bytes(request))) {
        return Ok(SourceBytes::Memory(bytes));
    }
    let mut bytes = Scratch::read(size).map_err(|_| E_OUTOFMEMORY)?;
    read_into(request, &mut bytes, None)?;
    Ok(SourceBytes::Buffered(bytes))
}

/// Fills `out` (the source size) from the request's file or memory, or from what
/// it shares with others (`span`).
fn read_into(request: &Request, out: &mut [u8], span: Option<&together::Span>) -> Result<(), HRESULT> {
    let _zone = leonida_tracy::zone!("dstorage: read");
    stats::timed(Phase::Read, || match span.and_then(|span| span.bytes(request)) {
        Some(bytes) => {
            out.copy_from_slice(bytes);
            Ok(())
        }
        None => read_from(request, out),
    })
}

fn read_from(request: &Request, out: &mut [u8]) -> Result<(), HRESULT> {
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `out.len()` bytes until completion.
        out.copy_from_slice(unsafe { std::slice::from_raw_parts(request.source.cast(), out.len()) });
        return Ok(());
    }
    // SAFETY: a file object we created; `QueuedRequest` holds a reference on
    // it until the request finishes.
    let state = &unsafe { &*request.source.cast::<Instance<File>>() }.state;
    state.read_at(out, request.offset)
}

/// Gives back the memory held to save work, where Windows has none left for
/// a request: the copies waiting for the drive and the decoded results kept.
/// Requests under way have bytes of their own.
#[cold]
fn release_caches() {
    store::release_queued();
    inflate_cache::release_decoded();
}

/// Fills `out` from `file` at `offset`; on an error, the bytes read before it.
#[inline]
fn read_exact_at(file: &std::fs::File, out: &mut [u8], offset: u64) -> Result<(), (usize, HRESULT)> {
    read_exact_with(out, offset, |buf, at| shield::waits(|| file.seek_read(buf, at)), release_caches)
}

/// The waits before a read Windows refused for want of memory is asked again,
/// in milliseconds: some 1.5 s in all.
const PRESSURE_WAITS_MS: [u64; 8] = [2, 5, 10, 20, 50, 100, 300, 1000];

/// Whether Windows refused a read for memory or resources it may have again in
/// a moment, not for the read itself.
fn short_of_memory(error: &std::io::Error) -> bool {
    use windows_sys::Win32::Foundation::{
        ERROR_COMMITMENT_LIMIT, ERROR_NO_SYSTEM_RESOURCES, ERROR_NONPAGED_SYSTEM_RESOURCES, ERROR_NOT_ENOUGH_MEMORY,
        ERROR_OUTOFMEMORY, ERROR_PAGED_SYSTEM_RESOURCES, ERROR_WORKING_SET_QUOTA,
    };
    error.raw_os_error().is_some_and(|code| {
        [
            ERROR_NOT_ENOUGH_MEMORY,
            ERROR_OUTOFMEMORY,
            ERROR_NO_SYSTEM_RESOURCES,
            ERROR_NONPAGED_SYSTEM_RESOURCES,
            ERROR_PAGED_SYSTEM_RESOURCES,
            ERROR_WORKING_SET_QUOTA,
            ERROR_COMMITMENT_LIMIT,
        ]
        .contains(&(code as u32))
    })
}

#[inline]
fn read_exact_with(
    out: &mut [u8],
    offset: u64,
    read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    release: impl FnOnce(),
) -> Result<(), (usize, HRESULT)> {
    read_exact_waiting(out, offset, read, release, |wait| shield::waits(|| std::thread::sleep(wait)))
}

/// [`read_exact_with`], its waits made by `wait`. A read refused for want of
/// memory is asked again once `release` has given some back, then after each
/// of [`PRESSURE_WAITS_MS`]: the title takes a failed read of an archive for a
/// broken one, and stays on its loading screen or ends. Adapted from a
/// GPL-3.0-or-later port (docs/credits.md).
#[inline]
fn read_exact_waiting(
    out: &mut [u8],
    offset: u64,
    mut read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    release: impl FnOnce(),
    mut wait: impl FnMut(std::time::Duration),
) -> Result<(), (usize, HRESULT)> {
    let retries = inflate_cache::retries();
    let mut done = 0;
    let mut reclaim = retries.then_some(release);
    let mut waits = PRESSURE_WAITS_MS.iter().take(if retries { usize::MAX } else { 0 });
    while done < out.len() {
        match read(&mut out[done..], offset + done as u64) {
            Ok(0) => return Err((done, END_OF_FILE)),
            Ok(n) => done += n,
            // Even sub-KiB archive reads can fail at the Windows commit
            // limit. Shed the decoded cache once and resume at the first
            // unread byte; then wait for the memory, for a while.
            Err(error) if short_of_memory(&error) => {
                if let Some(release) = reclaim.take() {
                    release();
                } else if let Some(&ms) = waits.next() {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| {
                        tracing::warn!(%error, "DirectStorage: Windows has no memory for a read; asked again after a wait (said once)");
                    });
                    wait(std::time::Duration::from_millis(ms));
                } else {
                    return Err((done, from_win32(&error)));
                }
            }
            Err(error) => return Err((done, from_win32(&error))),
        }
    }
    Ok(())
}

/// Runs `fill` on the destination's first `len` bytes; `fill` returns how
/// many it produced. GPU-visible destinations are host memory like the
/// rest (GPU address = CPU address), so the address is written in place.
/// `into` is where the destination lies, asked at the request's enqueue
/// ([`Command::Read`]). One inside a mip handle's transient buffer
/// (`leonida_gpu::mips::read_into`) is the layer's own memory: written
/// there, with nothing announced. One that is a handle, or that runs past
/// such a buffer, is no memory to write: the request fails.
fn into_destination(
    request: &Request,
    into: Option<&Destination>,
    len: usize,
    fill: impl FnOnce(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<(), HRESULT> {
    let _zone = leonida_tracy::zone!("dstorage: into the destination");
    match into {
        Some(Destination::Title) => {}
        Some(Destination::Buffer(hold)) => {
            // SAFETY: the buffer holds the request's `destination_size`
            // bytes, at least `len`, and the request's hold keeps them until
            // it has run.
            let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
            let written = fill(out)?;
            // With `LEONIDA_MIPS_READ_POOL` the buffer's bytes are not zeroed
            // when it is made (a reused block holds an earlier read's): the
            // bytes no request brought are zeroed once every request into it
            // has landed (`leonida_gpu::mips` `zero_unbrought`), not here,
            // where they may be bytes another request that overlaps this one
            // brought. Without it, unused.
            hold.brought(written);
            return Ok(());
        }
        // (None: a page destination, which `execute` fails before.)
        Some(Destination::Refused) | None => return Err(E_INVALIDARG),
    }
    // Opens the guarded blocks. `fill` writes from user mode (a file read is
    // read beside first, see `execute`), so a block guarded again meanwhile
    // faults into the guard instead of failing the write.
    // (With locks the frame waits for, as the telling below: [`level`].)
    level::with_the_title(|| leonida_gpu::kernel_write_begins(request.destination as usize, len));
    // SAFETY: the title's destination holds `destination_size` bytes, at
    // least `len`, and nothing else writes it until completion.
    let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
    // The GPU side is told the bytes changed once they are in: `fill` reads
    // the file and decodes, and told before it a submission or a texture
    // drain that began meanwhile took the destination half written, with
    // nothing to tell it again. (After a failure too: part may be written.)
    // The guard tells it on every way out, a panic in `fill` included.
    let _wrote = WroteOnDrop {
        at: request.destination as usize,
        len,
        notify: |at, len| {
            level::with_the_title(|| leonida_gpu::kernel_wrote(at, len));
            #[cfg(test)]
            inflate_cache::tests::NOTIFIED.set(Some((at, len)));
        },
    };
    fill(out).map(drop)
}

/// Calls `notify(at, len)` when dropped: [`leonida_gpu::kernel_wrote`] after
/// `fill`, on a normal return, an error or an unwind alike.
struct WroteOnDrop<F: Fn(usize, usize)> {
    at: usize,
    len: usize,
    notify: F,
}

impl<F: Fn(usize, usize)> Drop for WroteOnDrop<F> {
    fn drop(&mut self) {
        (self.notify)(self.at, self.len);
    }
}

/// Slots by the 2020 order, which the argument shapes at
/// the title's call sites match (0x18, 0x20, 0x30 and 0x40 are called).
/// Spare slots follow, as on the factory: a method a newer interface adds
/// logs its offset instead of jumping into whatever lies past the table.
static QUEUE_VTABLE: Methods<16> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<Queue> as *const (),
    release::<Queue> as *const (),
    enqueue_request as *const (), // 0x18
    enqueue_status as *const (),  // 0x20
    missing::<5> as *const (),    // 0x28 (2020: fence signal)
    submit as *const (),          // 0x30
    missing::<7> as *const (),    // 0x38 (2020: cancel by tag)
    close as *const (),           // 0x40
    missing::<9> as *const (),    // 0x48 (2020: error event)
    missing::<10> as *const (),   // 0x50 (2020: error record)
    missing::<11> as *const (),   // 0x58 (2020: queue info)
    missing::<12> as *const (),
    missing::<13> as *const (),
    missing::<14> as *const (),
    missing::<15> as *const (),
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dstorage",
        dlls: &["xcrdapi.dll"],
        exports: vec![hle_export!(DStorageGetFactory)],
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    #[test]
    fn invalid_source_errors_include_a_repair_hint() {
        assert!(failure_hint(INVALID_DATA).is_some_and(|hint| {
            hint.contains("compressed source") && hint.contains("verify its game files")
        }));
        assert!(failure_hint(END_OF_FILE).is_some_and(|hint| {
            hint.contains("requested range") && hint.contains("file size")
        }));
        assert_eq!(failure_hint(E_INVALIDARG), None);
    }

    /// The queue's table has spare slots past the 2020 ones, each its own
    /// logging stub, so a newer method never jumps past the table.
    #[test]
    fn the_queue_table_has_room_after_its_last_method() {
        let table = &QUEUE_VTABLE.0;
        assert!(table.len() >= 16, "{} slots", table.len());
        let spares = &table[12..];
        assert!(spares.iter().all(|f| !f.is_null()));
        for (i, f) in spares.iter().enumerate() {
            assert!(!spares[..i].contains(f), "spare slot {} repeats", 12 + i);
        }
    }

    #[test]
    fn the_staging_gate_charges_plain_files_and_the_overlapping_decode_buffers() {
        let base = Request {
            options: 0, destination: std::ptr::null_mut(), _page_offset: 0, destination_size: 64 << 20,
            source: std::ptr::null(), offset: 0, source_size: 8 << 20, intermediate_size: 24 << 20,
            tag: 0, name: std::ptr::null(),
        };
        let size = |options| staging_bytes(&Request { options, ..base });
        assert_eq!(size(0) * 4, STAGING);
        assert_eq!(size(MEMORY_SOURCE), 0);
        assert_eq!(size(ZLIB), 8 << 20);
        assert_eq!(size(ZLIB | 2), STAGING);
        assert_eq!(size(MEMORY_SOURCE | ZLIB | 2), 24 << 20);
    }

    /// Workers reading one file at once each read through a handle of
    /// their own, which is kept for the next read.
    #[test]
    fn concurrent_reads_of_a_file_take_handles_of_their_own() {
        let path = std::env::temp_dir().join(format!("leonida-dstorage-readers-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let state = File {
            generation: 0,
            length: None,
            file: std::fs::File::open(&path).unwrap(),
            readers: Mutex::new(Vec::new()),
            no_readers: AtomicBool::new(false),
            id: None,
        };
        let (mut a, mut b) = (state.reader().unwrap(), state.reader().unwrap());
        let handles = [state.file.as_raw_handle(), a.as_raw_handle(), b.as_raw_handle()];
        assert!(handles[0] != handles[1] && handles[0] != handles[2] && handles[1] != handles[2]);
        // Each its own file object (a duplicated handle would share one, and
        // its reads would still wait for each other): positions are apart.
        use std::io::Seek;
        a.seek(std::io::SeekFrom::Start(9)).unwrap();
        assert_eq!(b.stream_position().unwrap(), 0);
        state.readers.lock().unwrap().extend([a, b]);

        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
        let request = Request {
            options: 0, destination: std::ptr::null_mut(), _page_offset: 0, destination_size: 16,
            source: file.cast_const(), offset: 40, source_size: 16, intermediate_size: 0, tag: 0,
            name: std::ptr::null(),
        };
        let mut out = [0u8; 16];
        assert_eq!(read_from(&request, &mut out), Ok(()));
        assert_eq!(out[..], bytes[40..56]);
        let mut past = [0u8; 32];
        assert_eq!(read_from(&request, &mut past), Err(END_OF_FILE));
        // SAFETY: created above and not shared.
        assert_eq!(unsafe { &*file.cast::<Instance<File>>() }.state.readers.lock().unwrap().len(), 2);
        release::<File>(file.cast());
        std::fs::remove_file(&path).unwrap();
    }

    /// Only a drive known not to seek reads side by side: one that seeks,
    /// or one the host can't tell, keeps reading through its one handle.
    #[test]
    fn only_a_drive_known_not_to_seek_reads_side_by_side() {
        let path = std::env::temp_dir().join(format!("leonida-dstorage-seeks-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        for (seeks, side_by_side) in [(Some(false), true), (Some(true), false), (None, false)] {
            let state = File::new(std::fs::File::open(&path).unwrap(), seeks, None);
            assert_eq!(state.reader().is_some(), side_by_side, "{seeks:?}");
            let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
            let request = Request {
                options: 0, destination: std::ptr::null_mut(), _page_offset: 0, destination_size: 16,
                source: file.cast_const(), offset: 8, source_size: 16, intermediate_size: 0, tag: 0,
                name: std::ptr::null(),
            };
            let mut out = [0u8; 16];
            assert_eq!(read_from(&request, &mut out), Ok(()));
            assert_eq!(out[..], bytes[8..24]);
            // A reopened handle is kept for the next read; none is opened otherwise.
            // SAFETY: created above and not shared.
            let kept = unsafe { &*file.cast::<Instance<File>>() }.state.readers.lock().unwrap().len();
            assert_eq!(kept, usize::from(side_by_side), "{seeks:?}");
            release::<File>(file.cast());
        }

        // The real query, through `open_file`: the file starts the way
        // `File::new` says for whatever this drive answers.
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut raw = std::ptr::null_mut();
        assert_eq!(open_file(std::ptr::null(), wide.as_ptr(), std::ptr::null(), &mut raw), 0);
        // SAFETY: just created and not shared.
        let state = &unsafe { &*raw.cast::<Instance<File>>() }.state;
        assert_eq!(state.no_readers.load(Ordering::Relaxed), seek_penalty(&state.file) != Some(false));
        release::<File>(raw.cast());
        std::fs::remove_file(&path).unwrap();
    }

    /// A file the host refuses to reopen (here: held without sharing)
    /// stops trying and reads through its own handle, to the end and past.
    #[test]
    fn a_file_that_cannot_be_reopened_reads_through_its_own_handle() {
        use std::os::windows::fs::OpenOptionsExt;
        let path = std::env::temp_dir().join(format!("leonida-dstorage-unshared-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let state = File {
            generation: 0,
            length: None,
            file: std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap(),
            readers: Mutex::new(Vec::new()),
            no_readers: AtomicBool::new(false),
            id: None,
        };
        assert!(state.reader().is_none());
        assert!(state.no_readers.load(Ordering::Relaxed));

        let file = Instance::create(Object::new("dstorage file", &FILE_VTABLE), state);
        let request = |offset| Request {
            options: 0, destination: std::ptr::null_mut(), _page_offset: 0, destination_size: 16,
            source: file.cast_const(), offset, source_size: 16, intermediate_size: 0, tag: 0,
            name: std::ptr::null(),
        };
        for _ in 0..2 {
            let mut out = [0u8; 16];
            assert_eq!(read_from(&request(48), &mut out), Ok(()));
            assert_eq!(out[..], bytes[48..64]);
            assert_eq!(read_from(&request(56), &mut out), Err(END_OF_FILE));
        }
        // SAFETY: created above and not shared.
        assert!(unsafe { &*file.cast::<Instance<File>>() }.state.readers.lock().unwrap().is_empty());
        release::<File>(file.cast());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn archive_pressure_reclaims_once_and_resumes_at_the_unread_suffix() {
        let released = std::cell::Cell::new(false);
        let mut out = [0; 4];
        let mut calls = 0;
        let result = read_exact_with(&mut out, 17, |buf, at| {
            calls += 1;
            match calls {
                1 => {
                    assert_eq!(at, 17);
                    buf[..2].copy_from_slice(b"ab");
                    Ok(2)
                }
                2 => Err(std::io::Error::from_raw_os_error(1450)),
                3 => {
                    assert!(released.get());
                    assert_eq!(at, 19);
                    buf.copy_from_slice(b"cd");
                    Ok(2)
                }
                _ => unreachable!(),
            }
        }, || released.set(true));
        assert_eq!(result, Ok(()));
        assert_eq!(&out, b"abcd");
    }

    #[test]
    fn archive_pressure_is_bounded_and_other_errors_pass_through() {
        let pressure = 0x8007_05aau32 as i32;
        let denied = 0x8007_0005u32 as i32;
        for (first, last, expected, done, reclaims, waited) in [
            (5, Ok(0), denied, 2, 0, &[][..]),
            (1450, Err(1450), pressure, 3, 1, &PRESSURE_WAITS_MS[..]),
            (1450, Err(5), denied, 3, 1, &[]),
            (1450, Ok(0), END_OF_FILE, 3, 1, &[]),
        ] {
            let mut out = [0; 4];
            let mut steps = [Ok(2), Err(first), Ok(1)].into_iter();
            let mut releases = 0;
            let mut waits = Vec::new();
            let result = read_exact_waiting(
                &mut out,
                17,
                |buf, at| {
                    assert_eq!(at + buf.len() as u64, 21);
                    match steps.next().unwrap_or(last) {
                        Ok(n) => {
                            buf[..n].fill(1);
                            Ok(n)
                        }
                        Err(code) => Err(std::io::Error::from_raw_os_error(code)),
                    }
                },
                || releases += 1,
                |time| waits.push(time.as_millis() as u64),
            );
            assert_eq!(result, Err((done, expected)));
            assert_eq!(releases, reclaims);
            assert_eq!(waits, waited);
            assert_eq!(out, if done == 2 { [1, 1, 0, 0] } else { [1, 1, 1, 0] });
        }
    }

    #[test]
    fn a_read_refused_for_memory_is_asked_again_until_it_is_there() {
        let error = std::io::Error::from_raw_os_error;
        assert!([8, 14, 1450, 1451, 1452, 1453, 1455].into_iter().all(|code| short_of_memory(&error(code))));
        assert!([2, 5, 38, 1454].into_iter().all(|code| !short_of_memory(&error(code))));
        assert!(PRESSURE_WAITS_MS.iter().sum::<u64>() < 2000);

        let mut refusals = [1455, 8, 14].into_iter();
        let (mut out, mut releases, mut waits) = ([0; 4], 0, Vec::new());
        let result = read_exact_waiting(
            &mut out,
            100,
            |buf, at| {
                assert_eq!(at, 100);
                if let Some(code) = refusals.next() {
                    return Err(error(code));
                }
                buf.copy_from_slice(b"wxyz");
                Ok(4)
            },
            || releases += 1,
            |time| waits.push(time.as_millis()),
        );
        assert_eq!((result, &out, releases), (Ok(()), b"wxyz", 1));
        assert_eq!(waits, [2, 5]);
    }

    /// Held by each test that uses the program's one scheduler: a test that
    /// takes a read from it by hand would take another test's, which then
    /// waits for a read nobody makes.
    fn alone_on_the_scheduler() -> std::sync::MutexGuard<'static, ()> {
        static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ALONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn queue_for_test() -> *mut Instance<Queue> {
        let desc = QueueDesc { source_type: 0, capacity: 8, priority: 0, name: std::ptr::null(), unknown: 1 };
        let mut raw = std::ptr::null_mut();
        assert_eq!(create_queue(std::ptr::null(), &desc, std::ptr::null(), &mut raw), S_OK);
        raw.cast()
    }

    #[test]
    fn cancelling_a_queue_leaves_an_overlapping_running_read_protected() {
        let _alone = alone_on_the_scheduler();
        let (a, b) = (queue_for_test(), queue_for_test());
        let mut bytes = [0u8; 96];
        let source = [1u8; 32];
        let at = bytes.as_ptr() as usize;
        let r = Request {
            options: MEMORY_SOURCE, destination: bytes.as_mut_ptr().cast(), _page_offset: 0, destination_size: 32,
            source: source.as_ptr().cast(), offset: 0, source_size: 32, intermediate_size: 0, tag: 0, name: std::ptr::null(),
        };
        enqueue_request(a, &r);
        enqueue_request(b, &r);
        enqueue_request(b, &Request { destination: bytes[64..].as_mut_ptr().cast(), ..r });
        assert!(destination_in_flight(at + 64, 32));

        let scheduler = scheduler().unwrap();
        let job = {
            let mut lanes = scheduler.lock();
            // SAFETY: the test holds its newly created queue until `release`.
            let id = unsafe { (*a).state.id };
            lanes.submit(id);
            assert!(lanes.destinations.meets(at, 32));
            let job = lanes.start().expect("the submitted read");
            assert_eq!(job.lane, id);
            job
        };
        close(b);
        assert!(!destination_in_flight(at + 64, 32));
        assert!(destination_in_flight(at + 31, 1));
        scheduler.lock().finish(&job, Err(E_INVALIDARG));
        assert!(!destination_in_flight(at, 32));
        release(a);
        release(b);
    }

    #[test]
    fn dstorage_workers_are_capped_by_installed_memory() {
        assert_eq!(dstorage_workers_for(Some(15), 16), 4);
        assert_eq!(dstorage_workers_for(Some(16), 16), 4);
        assert_eq!(dstorage_workers_for(Some(17), 16), 6);
        assert_eq!(dstorage_workers_for(Some(23), 16), 6);
        assert_eq!(dstorage_workers_for(Some(24), 16), 6);
        assert_eq!(dstorage_workers_for(Some(25), 16), 12);
        assert_eq!(dstorage_workers_for(Some(31), 24), 12);
        assert_eq!(dstorage_workers_for(Some(32), 16), 12);
        assert_eq!(dstorage_workers_for(Some(33), 32), 16);
        assert_eq!(dstorage_workers_for(Some(63), 32), 16);
        assert_eq!(dstorage_workers_for(Some(64), 32), 16);
        assert_eq!(dstorage_workers_for(Some(65), 32), 24);
        assert_eq!(dstorage_workers_for(Some(128), 32), 24);
        assert_eq!(dstorage_workers_for(None, 12), 8);
        assert_eq!(dstorage_workers_for(Some(32), 4), 4);
        assert_eq!(dstorage_workers_for(Some(16), 0), 1);
    }

    #[test]
    fn small_cards_default_to_four_workers_and_an_explicit_count_wins() {
        use WorkersWhy::{Default as Unchanged, Explicit, SmallCard};
        // DXGI's DedicatedVideoMemory in MiB, as cards report it.
        let (gb6, gb8, gb8_5, gb10, gb12, gb24) = (6_144, 8_188, 8_704, 10_240, 12_282, 24_564);
        assert_eq!(workers_choice(None, Some(gb6), 16), (4, SmallCard));
        assert_eq!(workers_choice(None, Some(gb8), 16), (4, SmallCard));
        assert_eq!(workers_choice(None, Some(gb8_5), 16), (4, SmallCard));
        assert_eq!(workers_choice(None, Some(gb8_5 + 1), 16), (16, Unchanged));
        assert_eq!(workers_choice(None, Some(gb10), 16), (16, Unchanged));
        assert_eq!(workers_choice(None, Some(gb12), 12), (12, Unchanged));
        assert_eq!(workers_choice(None, Some(gb24), 24), (24, Unchanged));
        // Never more than the current default (a 2-thread CPU keeps 2).
        assert_eq!(workers_choice(None, Some(gb8), 2), (2, SmallCard));
        // An explicit count wins both ways.
        assert_eq!(workers_choice(Some(16), Some(gb8), 16), (16, Explicit));
        assert_eq!(workers_choice(Some(4), Some(gb24), 24), (4, Explicit));
        assert_eq!(workers_choice(Some(0), None, 8), (1, Explicit));
        assert_eq!(workers_choice(Some(100), None, 8), (64, Explicit));
        // Memory not known: the current behaviour.
        assert_eq!(workers_choice(None, None, 16), (16, Unchanged));
        assert_eq!(workers_choice(None, None, 8), (8, Unchanged));
        // APUs and integrated GPUs (below 2 GiB): the current behaviour.
        assert_eq!(workers_choice(None, Some(128), 16), (16, Unchanged));
        assert_eq!(workers_choice(None, Some(512), 16), (16, Unchanged));
        assert_eq!(workers_choice(None, Some(2_047), 16), (16, Unchanged));
        assert_eq!(workers_choice(None, Some(2_048), 16), (4, SmallCard));
        assert_eq!(WorkersWhy::SmallCard.name(), "small card (\u{2264} 8.5 GiB)");
    }

    #[test]
    fn scheduler_is_none_when_no_worker_started() {
        // Pure construction: the started count is a field, so no spawn
        // failure needs staging; `available` is the decision `scheduler` makes.
        let with_workers = |started| {
            Box::leak(Box::new(Scheduler {
                lanes: Mutex::new(test_lanes(32 << 20)),
                work: Condvar::new(),
                finished: Condvar::new(),
                workers_started: AtomicUsize::new(started),
            }))
        };
        let none: &'static Scheduler = with_workers(0);
        assert!(available(none).is_none());
        let some: &'static Scheduler = with_workers(1);
        assert!(std::ptr::eq(
            available(some).expect("a worker started"),
            some
        ));
    }

    /// Installed memory as the system reports it, a little under its name.
    #[test]
    fn dstorage_workers_go_by_the_processor() {
        let pool = |ram, threads, ecores| {
            let base = dstorage_workers_for(Some(ram), threads);
            let primary = streaming_workers(base, threads, ecores);
            (primary, streaming_overflow(base, primary, ecores))
        };
        // Cores of one kind.
        assert_eq!(pool(15, 12, 0), (2, 2));
        assert_eq!(pool(31, 16, 0), (2, 2));
        assert_eq!(pool(32, 17, 0), (4, 2));
        assert_eq!(pool(64, 24, 0), (4, 2));
        assert_eq!(pool(16, 24, 0), (4, 0));
        assert_eq!(pool(32, 25, 0), (12, 0));
        assert_eq!([pool(32, 1, 0), pool(32, 2, 0), pool(32, 3, 0)], [(1, 0), (2, 0), (2, 1)]);
        // Hybrid: 6P+4E, 6P+8E, 8P+8E, 6P+8E+2LPE, 8P+16E.
        assert_eq!(pool(31, 16, 4), (4, 0));
        assert_eq!(pool(31, 20, 8), (8, 0));
        assert_eq!(pool(31, 24, 8), (8, 0));
        assert_eq!(pool(39, 22, 8), (8, 0));
        assert_eq!(pool(63, 32, 16), (8, 0));
        // Little installed memory still caps them.
        assert_eq!(pool(15, 24, 8), (4, 0));
    }

    #[test]
    fn overflow_workers_only_with_the_switch_on_small_cpus() {
        assert_eq!(burst_workers_for(4, 8, 0, false), (4, 0));
        assert_eq!(burst_workers_for(4, 8, 0, true), (2, 2));
        assert_eq!(burst_workers_for(3, 12, 0, true), (2, 1));
        assert_eq!(burst_workers_for(2, 4, 0, true), (2, 0));
        assert_eq!(burst_workers_for(12, 16, 0, true), (12, 0));
        // A hybrid processor keeps its workers and gets no overflow ones.
        assert_eq!(burst_workers_for(4, 12, 4, true), (4, 0));
        assert_eq!(burst_workers_for(4, 12, 2, true), (2, 2));
    }

    #[test]
    fn failed_spawns_go_to_primaries_first_and_none_started_is_none() {
        assert_eq!(spawn_workers(2, 2, |_, _| false), None);
        // Only the last attempt starts: it is a primary, not an overflow worker.
        let mut roles = Vec::new();
        assert_eq!(
            spawn_workers(2, 2, |i, overflow| {
                roles.push(overflow);
                i == 3
            }),
            Some((1, 0))
        );
        assert_eq!(roles, [false, false, false, false]);
        roles.clear();
        assert_eq!(
            spawn_workers(2, 2, |i, overflow| {
                roles.push(overflow);
                i != 0
            }),
            Some((2, 1))
        );
        assert_eq!(roles, [false, false, false, true]);
    }

    #[test]
    fn overflow_worker_sleeps_on_light_load_and_helps_on_backlog_or_urgent_reads() {
        let mut lanes = test_lanes(STAGING);
        lanes.burst_threshold = Some(4);
        lanes.lanes.insert(1, Lane::new(0, 16)); // normal (class 1)
        lanes.lanes.insert(2, Lane::new(1, 16)); // high (class 2)
        let work = Condvar::new();
        for _ in 0..3 {
            push_read(&mut lanes, 1, 1 << 20);
        }
        assert!(lanes.start_for(true, &work).is_none());
        assert!(!lanes.starved, "declining for a light load starves nothing");
        push_read(&mut lanes, 1, 1 << 20);
        let helped = lanes.start_for(true, &work).expect("four queued reads wake an overflow worker");
        assert!(helped.burst);
        lanes.finish(&helped, Ok(()));
        assert_eq!(lanes.busy_primaries, 0, "an overflow read is not a primary's");
        for _ in 0..3 {
            let job = lanes.start_for(false, &work).unwrap();
            lanes.finish(&job, Ok(()));
        }
        assert_eq!(lanes.busy_primaries, 0);
        push_read(&mut lanes, 1, 2 << 20);
        push_read(&mut lanes, 1, 2 << 20);
        let p1 = lanes.start_for(false, &work).unwrap();
        let p2 = lanes.start_for(false, &work).unwrap();
        assert_eq!(lanes.busy_primaries, 2);
        push_read(&mut lanes, 2, 1 << 20);
        let urgent = lanes.start_for(true, &work).expect("an urgent read behind busy primaries wakes it");
        assert_eq!(urgent.lane, 2);
        for job in [urgent, p1, p2] {
            lanes.finish(&job, Ok(()));
        }
        assert_eq!(lanes.busy_primaries, 0);
    }

    #[test]
    fn without_overflow_workers_nothing_changes() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(0, 64));
        for _ in 0..16 {
            push_read(&mut lanes, 1, 4096);
        }
        assert!(!lanes.burst_needed());
        assert!(lanes.start_for(true, &Condvar::new()).is_none());
        assert!(lanes.start_for(false, &Condvar::new()).is_some());
    }

    fn test_lanes(staging: u64) -> Lanes {
        Lanes {
            lanes: HashMap::new(),
            destinations: Default::default(),
            next_id: 0,
            next_seq: 0,
            staged: 0,
            staging,
            starved: false,
            blocked: None,
            waited_first: false,
            waited_in_a_row: 0,
            ring_order: false,
            batches: Default::default(),
            clock: [0; PRIORITY_CLASSES],
            now: 0,
            lane_now: [0; PRIORITY_CLASSES],
            primary_workers: 2,
            busy_primaries: 0,
            burst_threshold: None,
            finished_waiters: 0,
        }
    }

    fn test_req(source_size: u32, options: u64) -> Request {
        Request {
            options,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: source_size,
            source: std::ptr::null(),
            offset: 0,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        }
    }

    /// A status entry of its own put behind what lane `id` holds; what is
    /// returned keeps its array.
    fn push_status(lanes: &mut Lanes, id: u64) -> Status {
        let state = StatusArray::new(1, lanes.waited_first || lanes.ring_order);
        assert!(state.begin(0));
        let array: Array = Instance::create(Object::new("dstorage status array", &STATUS_VTABLE), state).cast();
        let status = || Status { array, index: 0, submitted: Stamp::now(), at_us: 0 };
        let kept = status();
        add_ref_instance(array);
        lanes.lanes.get_mut(&id).unwrap().unsubmitted.push(Command::Status(status()));
        lanes.submit(id);
        kept
    }

    fn asked(status: &Status, now: u64) -> HRESULT {
        // SAFETY: the array it holds.
        unsafe { &*status.array }.state.asked(0, || now)
    }

    /// Two real-time lanes: one read in lane 1, whose turn it is, and `reads`
    /// in lane 2 before a status entry.
    fn two_real_time(reads: usize, waited_first: bool) -> (Lanes, Status) {
        let mut lanes = test_lanes(STAGING);
        lanes.waited_first = waited_first;
        for id in [1, 2] {
            lanes.lanes.insert(id, Lane::new(2, 128));
        }
        push_read(&mut lanes, 1, 32);
        for _ in 0..reads {
            push_read(&mut lanes, 2, 32);
        }
        let status = push_status(&mut lanes, 2);
        (lanes, status)
    }

    #[test]
    fn the_first_question_of_a_pending_entry_is_noted_once_for_each_use_of_it() {
        let state = StatusArray::new(1, true);
        assert_eq!(state.asked(0, || unreachable!()), S_OK);
        assert_eq!(state.asked(1, || unreachable!()), E_INVALIDARG);
        assert!(!state.begin(1) && state.begin(0));
        // The entry completes and is used again between the question and its note.
        let during = || {
            state.entries[0].store(S_OK, Ordering::Release);
            assert!(state.begin(0));
            10
        };
        assert_eq!(state.asked(0, during), E_PENDING);
        assert_eq!(state.waits[0].load(Ordering::Relaxed) & 1, 1, "not noted on the new use");
        assert_eq!(state.asked(0, || 20), E_PENDING);
        assert_eq!(state.asked(0, || unreachable!()), E_PENDING);
        assert_eq!(state.waits[0].load(Ordering::Relaxed), 20 << 1);
        // Switched off: nothing is kept and no clock is read.
        let off = StatusArray::new(1, false);
        assert!(off.waits.is_empty() && off.begin(0));
        assert_eq!(off.asked(0, || unreachable!()), E_PENDING);
    }

    #[test]
    fn the_end_of_a_real_time_batch_the_title_waits_for_goes_first() {
        // On, asked for, reads left, microseconds since: the lane that starts.
        for (on, asks, reads, since, lane) in [
            (true, true, 32, WAITED_US, 2),
            (false, true, 1, WAITED_US, 1),
            (true, false, 1, WAITED_US, 1),
            (true, true, 1, WAITED_US - 1, 1),
            (true, true, 33, WAITED_US, 1),
        ] {
            let (mut lanes, status) = two_real_time(reads, on);
            push_read(&mut lanes, 2, 32); // (Behind the entry: does not count.)
            assert_eq!(status.waited_since(), None);
            if asks {
                assert_eq!(asked(&status, 7), E_PENDING);
            }
            let job = lanes.start_at(|| 7 + since).unwrap();
            assert_eq!(job.lane, lane, "{on} {asks} {reads} {since}");
            lanes.finish(&job, Ok(()));
        }
        // Another class: its turn, and nothing is looked at.
        for priority in [-1, 0, 1] {
            let (mut lanes, status) = two_real_time(1, true);
            assert_eq!(asked(&status, 7), E_PENDING);
            for lane in lanes.lanes.values_mut() {
                lane.class = Lane::new(priority, 8).class;
            }
            assert_eq!(lanes.start_at(|| unreachable!()).unwrap().lane, 1);
        }
    }

    #[test]
    fn the_lane_whose_turn_it_is_gets_every_fourth() {
        let (mut lanes, status) = two_real_time(8, true);
        assert_eq!(asked(&status, 1), E_PENDING);
        let started: Vec<u64> = (0..5)
            .map(|_| {
                let job = lanes.start_at(|| 1 + WAITED_US).unwrap();
                lanes.finish(&job, Ok(()));
                job.lane
            })
            .collect();
        assert_eq!(started, [2, 2, 2, 1, 2]);
        // A lane that comes does not start behind what went first: its time is
        // that of the lane whose turn it was.
        let (mut lanes, status) = two_real_time(8, true);
        assert_eq!(asked(&status, 1), E_PENDING);
        lanes.start_at(|| 1 + WAITED_US).unwrap();
        assert_eq!((lanes.lane_now[REAL_TIME], lanes.lanes[&2].clock), (0, 32));
    }

    #[test]
    fn a_batch_that_goes_first_ends_at_its_entry_and_none_passes_one_short_of_room() {
        let (mut lanes, status) = two_real_time(2, true);
        push_read(&mut lanes, 2, 32);
        assert_eq!(asked(&status, 1), E_PENDING);
        for _ in 0..2 {
            let job = lanes.start_at(|| 1 + WAITED_US).unwrap();
            assert_eq!(job.lane, 2);
            assert_eq!(asked(&status, 9), E_PENDING);
            lanes.finish(&job, Ok(()));
        }
        assert_eq!(asked(&status, 9), S_OK);
        assert_eq!(lanes.start_at(|| u64::MAX).unwrap().lane, 1, "the read past the entry waits its turn");
        // Lane 1 waits for room: what passes it is what passed it before.
        let mut lanes = test_lanes(64);
        lanes.waited_first = true;
        lanes.staged = 32;
        for (id, size) in [(1, 64), (2, 16), (3, 16)] {
            lanes.lanes.insert(id, Lane::new(2, 8));
            push_read(&mut lanes, id, size);
        }
        let status = push_status(&mut lanes, 3);
        assert_eq!(asked(&status, 1), E_PENDING);
        assert_eq!(lanes.start_at(|| u64::MAX).unwrap().lane, 2);
    }

    #[test]
    fn only_the_first_primary_escapes_starvation_on_shared_cores() {
        for (class, ms, urgent) in [(1, 5, false), (1, 29, false), (1, 30, true),
            (2, 9, false), (2, 10, true), (3, 12, true), (0, 35, true)]
        {
            let boost = ReadBoost::for_read(false, 32, class, Duration::from_millis(ms));
            assert_eq!(boost == ReadBoost::Urgent, urgent);
            assert_eq!(active_priority(0, false, boost, false, 0), i32::from(urgent));
            assert_eq!(active_priority(0, false, boost, false, 1), 0);
            assert_eq!(active_priority(-1, true, boost, false, 2), if urgent { 0 } else { -1 });
        }
    }

    #[test]
    fn only_urgent_bursts_reach_normal_on_shared_cpus() {
        let base = BELOW_NORMAL;
        for large in [false, true] {
            for boost in [ReadBoost::None, ReadBoost::Normal, ReadBoost::Urgent] {
                let expected = match boost {
                    ReadBoost::None => base,
                    ReadBoost::Normal if !large => base,
                    _ => NORMAL,
                };
                assert_eq!(active_priority(base, true, boost, large, 2), expected);
            }
        }
    }

    #[test]
    fn priority_boost_is_bounded_by_work_and_explicit_settings() {
        let mut lanes = test_lanes(STAGING);
        lanes.lanes.insert(1, Lane::new(0, 16));
        for _ in 0..8 {
            push_read(&mut lanes, 1, 4096);
        }
        let first = lanes.start().unwrap();
        assert_ne!(first.boost, ReadBoost::None);
        assert_eq!(active_priority(0, false, first.boost, true, 1), 1);
        assert_eq!(active_priority(0, false, first.boost, false, 1), 0);
        lanes.burst_threshold = Some(4);
        let helper = lanes.start_for(true, &Condvar::new()).unwrap();
        assert_eq!(active_priority(-1, true, helper.boost, true, 2), 0);
        let shared = if helper.boost == ReadBoost::Urgent { 0 } else { -1 };
        assert_eq!(active_priority(-1, true, helper.boost, false, 2), shared);
        lanes.finish(&helper, Ok(()));
        lanes.finish(&first, Ok(()));
        let front = lanes.lanes.get_mut(&1).unwrap().reads.front_mut().unwrap();
        front.2.at -= Duration::from_millis(5);
        assert_ne!(lanes.start().unwrap().boost, ReadBoost::None);
        assert_eq!(active_priority(-1, true, ReadBoost::None, true, 2), -1);
        assert_eq!(active_priority(0, false, ReadBoost::None, true, 0), 0);
    }

    #[test]
    fn submit_keeps_command_capacity_and_global_read_order_across_batches() {
        let mut lanes = test_lanes(32 << 20);
        lanes.lanes.insert(1, Lane::new(0, 8));
        lanes.lanes.insert(2, Lane::new(0, 8));
        let mut capacity = None;
        let mut address = None;
        for (batch, id) in [1, 2, 1].into_iter().enumerate() {
            let lane = lanes.lanes.get_mut(&id).unwrap();
            for item in 0..4 {
                let mut request = test_req(16, 0);
                request.tag = (batch * 4 + item) as u64;
                lane.unsubmitted.push(Command::Read(QueuedRequest::new(request), None));
            }
            if id == 1 {
                let held = *capacity.get_or_insert(lane.unsubmitted.capacity());
                let at = *address.get_or_insert(lane.unsubmitted.as_ptr());
                assert_eq!(lane.unsubmitted.capacity(), held);
                assert_eq!(lane.unsubmitted.as_ptr(), at);
            }
            lanes.submit(id);
            let lane = &lanes.lanes[&id];
            assert!(lane.unsubmitted.is_empty());
            if id == 1 {
                assert_eq!(lane.unsubmitted.capacity(), capacity.unwrap());
                assert_eq!(lane.unsubmitted.as_ptr(), address.unwrap());
            }
        }
        assert_eq!(lanes.next_seq, 12);
        let mut reads: Vec<_> = lanes.lanes.values().flat_map(|lane| {
            lane.reads.iter().map(|(seq, request, _, _)| (*seq, request.tag))
        }).collect();
        reads.sort_unstable();
        assert_eq!(reads, (0..12).map(|n| (n, n)).collect::<Vec<_>>());
        lanes.submit(1);
        assert_eq!(lanes.next_seq, 12);
        assert_eq!(lanes.lanes[&1].unsubmitted.capacity(), capacity.unwrap());
    }

    fn status_array_for_test(count: u32) -> Array {
        let mut raw = std::ptr::null_mut();
        assert_eq!(create_status_array(std::ptr::null(), count, std::ptr::null(), std::ptr::null(), &mut raw), S_OK);
        raw.cast()
    }

    fn test_status(array: Array, index: u32) -> Command {
        add_ref_instance(array);
        unsafe { &*array }.state.entries[index as usize].store(E_PENDING, Ordering::Release);
        Command::Status(Status { array, index, submitted: Stamp::now(), at_us: 0 })
    }

    #[test]
    fn repeated_submit_preserves_status_boundaries_and_releases_status_ownership() {
        let array = status_array_for_test(2);
        let mut lanes = test_lanes(32 << 20);
        lanes.lanes.insert(1, Lane::new(0, 8));
        for _ in 0..3 {
            let lane = lanes.lanes.get_mut(&1).unwrap();
            lane.unsubmitted.push(Command::Read(QueuedRequest::new(test_req(16, 0)), None));
            lane.unsubmitted.push(test_status(array, 0));
            lane.unsubmitted.push(Command::Read(QueuedRequest::new(test_req(16, 0)), None));
            lane.unsubmitted.push(test_status(array, 1));
            lanes.submit(1);
            assert_eq!(unsafe { &*array }.refs.load(Ordering::Acquire), 3);
            let first = lanes.start().unwrap();
            let second = lanes.start().unwrap();
            lanes.finish(&second, Err(E_INVALIDARG));
            assert_eq!(status_result(array, 0), E_PENDING);
            assert_eq!(status_result(array, 1), E_PENDING);
            lanes.finish(&first, Ok(()));
            assert_eq!(status_result(array, 0), S_OK);
            assert_eq!(status_result(array, 1), E_INVALIDARG);
            assert_eq!(unsafe { &*array }.refs.load(Ordering::Acquire), 1);
            assert!(lanes.lanes[&1].statuses.is_empty());
            assert!(lanes.lanes[&1].running.is_empty());
        }
        release(array);
    }

    #[test]
    fn only_a_read_that_gave_staging_back_wakes_the_refused_workers() {
        assert!(wakes_starved(true, true));
        assert!(!wakes_starved(false, true));
        assert!(wakes_starved(false, false));
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(0, 8));
        push_read(&mut lanes, 1, 10 << 20);
        let mut early = lanes.start().unwrap();
        push_read(&mut lanes, 1, 4 << 20);
        let plain = lanes.start().unwrap();
        push_read(&mut lanes, 1, 12 << 20);
        assert!(lanes.start().is_none());
        assert!(lanes.starved);
        // Staging given back before the landing: that release woke them, the
        // finish frees nothing more.
        lanes.release_staging(&mut early);
        assert!(!lanes.finish(&early, Ok(())));
        assert!(lanes.finish(&plain, Ok(())));
        assert_eq!(lanes.staged, 0);
        assert!(lanes.start().is_some());
    }

    #[test]
    fn each_status_reports_the_first_failure_of_its_own_reads_only() {
        let array = status_array_for_test(3);
        let mut lanes = test_lanes(32 << 20);
        lanes.lanes.insert(1, Lane::new(0, 8));
        let lane = lanes.lanes.get_mut(&1).unwrap();
        for (index, reads) in [2u32, 0, 1].into_iter().enumerate() {
            for _ in 0..reads {
                lane.unsubmitted.push(Command::Read(QueuedRequest::new(test_req(16, 0)), None));
            }
            lane.unsubmitted.push(test_status(array, index as u32));
        }
        lanes.submit(1);
        let first = lanes.start().unwrap();
        let second = lanes.start().unwrap();
        let last = lanes.start().unwrap();
        lanes.finish(&last, Err(E_INVALIDARG));
        lanes.finish(&second, Err(E_OUTOFMEMORY));
        assert_eq!([0, 1, 2].map(|i| status_result(array, i)), [E_PENDING; 3]);
        lanes.finish(&first, Ok(()));
        assert_eq!([0, 1, 2].map(|i| status_result(array, i)), [E_OUTOFMEMORY, S_OK, E_INVALIDARG]);
        assert!(lanes.lanes[&1].failures.is_empty());
        assert!(lanes.lanes[&1].statuses.is_empty());
        release(array);
    }

    #[test]
    fn closing_unsubmitted_status_releases_ownership_without_completing_it() {
        let _alone = alone_on_the_scheduler();
        let queue = queue_for_test();
        let array = status_array_for_test(1);
        enqueue_status(queue, array, 0);
        assert_eq!(unsafe { &*array }.refs.load(Ordering::Acquire), 2);
        close(queue);
        assert_eq!(status_result(array, 0), E_PENDING);
        assert_eq!(unsafe { &*array }.refs.load(Ordering::Acquire), 1);
        release(queue);
        release(array);
    }

    include!("dstorage/submit_bench.rs");
    include!("dstorage/ring_tests.rs");
    include!("dstorage/together_tests.rs");

    /// A panic while decoding fails that request alone: it is reported as an
    /// error, its staging and running slot come back, and the next request
    /// is served as before.
    #[test]
    fn a_panic_while_decoding_fails_the_request_and_frees_its_staging() {
        let mut lanes = test_lanes(32 << 20);
        lanes.lanes.insert(1, Lane::new(1, 8));
        let panicking = Request { tag: tests_support::PANIC_TAG, ..test_req(4096, 0) };
        let lane = lanes.lanes.get_mut(&1).unwrap();
        lane.unsubmitted.push(Command::Read(QueuedRequest::new(panicking), None));
        lane.unsubmitted.push(Command::Read(QueuedRequest::new(test_req(4096, 0)), None));
        lanes.submit(1);

        let first = lanes.start().expect("first request starts");
        assert!(lanes.staged > 0 && first.staging > 0);
        let result = serve(&first.request, first.into.as_ref(), None);
        assert_eq!(result.err(), Some(E_FAIL));
        lanes.finish(&first, result.map(drop));
        assert_eq!(lanes.staged, 0);
        let lane = &lanes.lanes[&1];
        assert!(lane.running.is_empty());
        assert_eq!(lane.failures.get(&first.seq), Some(&E_FAIL));

        // The next one is still queued and starts and finishes normally
        // (no source or destination: the plain error of `execute`).
        let second = lanes.start().expect("the next request starts");
        assert_eq!(second.seq, first.seq + 1);
        let result = serve(&second.request, second.into.as_ref(), None);
        assert_eq!(result.err(), Some(E_INVALIDARG));
        lanes.finish(&second, result.map(drop));
        assert_eq!(lanes.staged, 0);
        assert!(lanes.lanes[&1].running.is_empty());
    }

    /// Without a panic `serve` is `execute`: same result, no rewriting.
    #[test]
    fn serve_without_a_panic_returns_what_execute_returns() {
        for options in [0, ZLIB, PAGE_DESTINATION, 1 << 40] {
            let request = test_req(64, options);
            assert_eq!(
                serve(&request, None, None).err(),
                execute(&request, None, None).err(),
                "options {options:#x}"
            );
        }
    }

    /// The write notice goes out on a normal return, an error and a panic.
    #[test]
    fn the_write_notice_is_sent_even_when_the_fill_panics() {
        let calls = std::cell::Cell::new(0);
        let seen = std::cell::Cell::new((0, 0));
        let notify = |at, len| {
            calls.set(calls.get() + 1);
            seen.set((at, len));
        };
        drop(WroteOnDrop { at: 0x1000, len: 64, notify });
        assert_eq!((calls.get(), seen.get()), (1, (0x1000, 64)));
        let run = std::panic::AssertUnwindSafe(|| {
            let _guard = WroteOnDrop { at: 0x2000, len: 8, notify };
            panic!("injected fill panic");
        });
        assert!(std::panic::catch_unwind(run).is_err());
        assert_eq!((calls.get(), seen.get()), (2, (0x2000, 8)));
    }

    fn push_read(lanes: &mut Lanes, id: u64, source_size: u32) {
        lanes
            .lanes
            .get_mut(&id)
            .unwrap()
            .unsubmitted
            .push(Command::Read(QueuedRequest::new(test_req(source_size, 0)), None));
        lanes.submit(id);
    }

    #[test]
    fn queue_priority_preserves_all_four_console_classes() {
        let classes = [-1, 0, 1, 2].map(|priority| Lane::new(priority, 8).class);
        assert_eq!(classes, [0, 1, 2, 3]);
        assert_eq!(Lane::new(i8::MIN, 8).class, 0);
        assert_eq!(Lane::new(i8::MAX, 8).class, 3);
    }

    #[test]
    fn realtime_lane_has_its_own_virtual_clock_after_high_starts() {
        let mut lanes = test_lanes(32 << 20);
        lanes.lanes.insert(1, Lane::new(1, 8));
        lanes.lanes.insert(2, Lane::new(1, 8));
        lanes.lanes.insert(3, Lane::new(2, 8));
        push_read(&mut lanes, 1, 1 << 20);
        push_read(&mut lanes, 2, 1 << 20);
        push_read(&mut lanes, 3, 1 << 20);

        // The first high-priority request ties at virtual time zero and starts
        // before real-time. Once high advances its class clock, real-time must
        // win before another high lane; the old three-class clamp merged them.
        let high = lanes.start().expect("high-priority request starts");
        assert_eq!(high.lane, 1);
        lanes.finish(&high, Ok(()));

        let realtime = lanes.start().expect("real-time request starts next");
        assert_eq!(realtime.lane, 3);
        lanes.finish(&realtime, Ok(()));
    }

    #[test]
    fn start_bypasses_head_of_line_blocking_across_lanes_and_allows_first_large_request() {
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 8));
        lanes.lanes.insert(2, Lane::new(0, 8));

        // First large request (> staging) is still allowed when staged == 0.
        push_read(&mut lanes, 1, 20 << 20);
        let mut large = lanes.start().expect("first large request allowed");
        assert_eq!(large.lane, 1);
        assert_eq!(lanes.staged, 20 << 20);
        lanes.release_staging(&mut large);
        assert_eq!(lanes.staged, 0);
        assert_eq!(large.staging, 0);
        lanes.finish(&large, Ok(()));
        assert_eq!(lanes.staged, 0);

        // Hold 10 MiB in flight; high-priority lane 1 wants 12 MiB (doesn't fit),
        // normal-priority lane 2 wants 4 MiB (fits) -> lane 2 starts instead of HoL blocking.
        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB request fits");
        assert_eq!(lanes.staged, 10 << 20);

        push_read(&mut lanes, 1, 12 << 20);
        push_read(&mut lanes, 2, 4 << 20);

        let small = lanes.start().expect("smaller lane 2 request bypasses HoL");
        assert_eq!(small.lane, 2);
        assert_eq!(lanes.staged, 14 << 20);
        assert!(!lanes.starved);

        // Now only lane 1's 12 MiB remains and doesn't fit -> starved.
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&hold, Ok(()));
        lanes.finish(&small, Ok(()));
        assert_eq!(lanes.staged, 0);
        let now_fits = lanes.start().expect("lane 1 fits once staging freed");
        assert_eq!(now_fits.lane, 1);
        lanes.finish(&now_fits, Ok(()));
    }

    #[test]
    fn start_prevents_hol_starvation_under_sustained_small_requests() {
        // 1. Sustained stream of small requests while a holding job keeps staging > 0.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 32));
        lanes.lanes.insert(2, Lane::new(0, 64));

        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB hold starts");
        assert_eq!(lanes.staged, 10 << 20);

        push_read(&mut lanes, 1, 12 << 20);
        for _ in 0..8 {
            push_read(&mut lanes, 2, 2 << 20);
        }

        let mut bypasses = 0usize;
        for _ in 0..(MAX_HOL_BYPASS + 4) {
            if let Some(job) = lanes.start() {
                assert_eq!(job.lane, 2, "only small fitting requests may bypass hold");
                bypasses += 1;
                lanes.finish(&job, Ok(()));
                push_read(&mut lanes, 2, 2 << 20);
            } else {
                assert!(lanes.starved);
                break;
            }
        }
        assert_eq!(bypasses, MAX_HOL_BYPASS);

        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 0);
        let large = lanes
            .start()
            .expect("blocked large winner starts immediately after drain");
        assert_eq!(large.lane, 1);
        assert_eq!(large.staging, 12 << 20);
        lanes.finish(&large, Ok(()));

        // 2. Partial drain where hold finishes while a 6 MiB bypass stays in flight:
        //    subsequent 6 MiB requests cannot keep staged >= 6 MiB forever.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 32));
        lanes.lanes.insert(2, Lane::new(0, 64));

        push_read(&mut lanes, 2, 8 << 20);
        let hold = lanes.start().expect("8 MiB hold starts");
        push_read(&mut lanes, 1, 12 << 20);
        push_read(&mut lanes, 2, 6 << 20);
        push_read(&mut lanes, 2, 6 << 20);

        let mut in_flight = lanes.start().expect("first 6 MiB bypasses hold");
        assert_eq!(in_flight.lane, 2);
        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 6 << 20);

        let mut total_bypasses = 1usize;
        for _ in 0..MAX_HOL_BYPASS {
            push_read(&mut lanes, 2, 6 << 20);
            if let Some(next) = lanes.start() {
                assert_eq!(next.lane, 2);
                total_bypasses += 1;
                lanes.finish(&in_flight, Ok(()));
                in_flight = next;
            } else {
                assert!(lanes.starved);
                break;
            }
        }
        assert_eq!(total_bypasses, MAX_HOL_BYPASS);
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&in_flight, Ok(()));
        assert_eq!(lanes.staged, 0);
        let large = lanes
            .start()
            .expect("12 MiB winner starts once remaining bypass drains");
        assert_eq!(large.lane, 1);
        lanes.finish(&large, Ok(()));

        // 3. Oversized winner (> staging) still starts at staged == 0 even with small stream.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 32));
        lanes.lanes.insert(2, Lane::new(0, 64));

        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB hold starts");
        push_read(&mut lanes, 1, 20 << 20);
        for _ in 0..8 {
            push_read(&mut lanes, 2, 2 << 20);
        }

        for _ in 0..MAX_HOL_BYPASS {
            let job = lanes.start().expect("bypass within budget");
            assert_eq!(job.lane, 2);
            lanes.finish(&job, Ok(()));
            push_read(&mut lanes, 2, 2 << 20);
        }
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 0);
        let oversized = lanes
            .start()
            .expect("oversized request starts when staged == 0");
        assert_eq!(oversized.lane, 1);
        assert_eq!(lanes.staged, 20 << 20);
        lanes.finish(&oversized, Ok(()));

        let resumed = lanes
            .start()
            .expect("small stream resumes once oversized finishes");
        assert_eq!(resumed.lane, 2);
        lanes.finish(&resumed, Ok(()));
    }

    /// One at a time for the tests that hand out a mip buffer. They ask
    /// `leonida_gpu::mips` what lies at their buffer's address after it is
    /// freed, and that table is the process's: run together, one test's new
    /// buffer can be given the address another's has just left, which then
    /// reads as a buffer where the test expects the title's own memory.
    fn mip_buffers() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn mip_handle_with_buffer(len: u64) -> (u64, *mut u8) {
        let handle = leonida_gpu::mips::hand_out(&leonida_gpu::mips::Range {
            kind: leonida_gpu::mips::Kind::Whole,
            texinfo: 0x1000,
            class: 0,
            desc: [0; 14],
            first: 0,
            size: len,
            cpu_read: true,
            shifted: false,
            content: None,
        });
        let ptr = leonida_gpu::mips::read_into(handle, 0, len);
        leonida_gpu::mips::issued(handle);
        assert!(leonida_gpu::mips::reads_pending(handle));
        // (Its destination is not asked for here: each one asked for is a request the buffer waits for.)
        (handle, ptr)
    }

    /// A request into a mip buffer writes only what it brings and says how
    /// many bytes that was: the bytes past them are left for the buffer's
    /// landing (`leonida_gpu::mips` `zero_unbrought`, with
    /// `LEONIDA_MIPS_READ_POOL`), where they may be another request's.
    #[test]
    fn a_buffer_destination_says_what_it_brought() {
        let _one = mip_buffers();
        let (handle, ptr) = mip_handle_with_buffer(64);
        // SAFETY: the buffer's 64 bytes, ours until the hold lands.
        unsafe { std::ptr::write_bytes(ptr, 0x5A, 64) };
        let into = leonida_gpu::mips::destination(ptr as usize, 64);
        let req = Request {
            options: MEMORY_SOURCE,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: std::ptr::null(),
            offset: 0,
            source_size: 64,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        into_destination(&req, Some(&into), 64, |out| {
            out[..10].fill(0x11);
            Ok(10)
        })
        .expect("written");
        let Destination::Buffer(hold) = &into else { panic!("a buffer destination") };
        assert_eq!(hold.brought_said(), 10);
        // SAFETY: as above.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, 64) };
        assert_eq!(bytes[..10], [0x11; 10]);
        assert_eq!(bytes[10..], [0x5A; 54], "nothing written past what it brought");
        leonida_gpu::mips::landed(into, false);
        assert!(!leonida_gpu::mips::reads_pending(handle));
        leonida_gpu::mips::release(handle);
    }

    /// A read into title memory is told level with the title, before and after, a failed one too, and is read and
    /// decoded at its worker's own priority.
    #[test]
    fn a_read_into_title_memory_is_told_level_with_the_title() {
        use level::tests::{HELD_AT, as_worker, priority};
        for (own, level) in [(BELOW_NORMAL, level::holding()), (NORMAL, NORMAL), (ABOVE_NORMAL, ABOVE_NORMAL)] {
            let mut memory = [0u8; 64];
            let at = memory.as_mut_ptr() as usize;
            as_worker(own, || {
                let request = Request {
                    options: MEMORY_SOURCE,
                    destination: at as *mut _,
                    _page_offset: 0,
                    destination_size: 64,
                    source: std::ptr::null(),
                    offset: 0,
                    source_size: 64,
                    intermediate_size: 0,
                    tag: 0,
                    name: std::ptr::null(),
                };
                for result in [Ok(64), Err(INVALID_DATA)] {
                    let told = into_destination(&request, Some(&Destination::Title), 64, |_| {
                        assert_eq!((HELD_AT.take(), priority()), (Some(level), own), "before");
                        result
                    });
                    assert_eq!(told, result.map(drop));
                    assert_eq!((HELD_AT.take(), priority()), (Some(level), own), "after {result:?}");
                }
            });
        }
    }

    /// The scheduler's own workers: never below the title's threads with its lock, nor as a read lands, one that
    /// failed too; and below them while they read, unless the read has waited. (Not with fewer than three workers, as on
    /// a small processor: the first two run a read into a mip buffer above the title's threads, [`shield`].)
    #[test]
    fn a_worker_is_below_the_title_for_its_read_alone() {
        use level::tests::{At, forget, lowest};
        let _alone = alone_on_the_scheduler();
        if scheduler().is_none_or(|scheduler| scheduler.lock().primary_workers < 3) {
            println!("skipped: fewer than three storage workers");
            return;
        }
        let _one = mip_buffers();
        let q = queue_for_test();
        let source = [3u8; 64];
        let least = level::holding();
        // (A read that waited 4 ms is raised, as one can under other tests: a few are tried.)
        for (tag, ok) in [(1, true), (tests_support::PANIC_TAG, false)] {
            forget();
            for _ in 0..100 {
                let array = status_array_for_test(1);
                let (handle, ptr) = mip_handle_with_buffer(64);
                enqueue_request(q, &Request {
                    options: MEMORY_SOURCE,
                    destination: ptr.cast(),
                    _page_offset: 0,
                    destination_size: 64,
                    source: source.as_ptr().cast(),
                    offset: 0,
                    source_size: 64,
                    intermediate_size: 0,
                    tag,
                    name: std::ptr::null(),
                });
                enqueue_status(q, array, 0);
                submit(q);
                while !is_complete(array, 0) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(status_result(array, 0) == S_OK, ok);
                leonida_gpu::mips::release(handle);
                if lowest(At::Read) == BELOW_NORMAL {
                    break;
                }
            }
            assert_eq!(lowest(At::Read), BELOW_NORMAL, "{ok}");
            assert!(lowest(At::Landed) >= least && lowest(At::Landed) != i32::MAX, "{ok}: {}", lowest(At::Landed));
            assert!(lowest(At::Locked) >= least && lowest(At::Locked) != i32::MAX, "{ok}: {}", lowest(At::Locked));
        }
        release::<Queue>(q.cast());
    }

    /// A plain file read into a mip buffer lands in it directly: the bytes
    /// asked for, said as brought, nothing past them; a read past the file's
    /// end fails the request (and so the buffer, at its landing).
    #[test]
    fn a_plain_file_read_goes_straight_into_a_mip_buffer() {
        let _one = mip_buffers();
        let path = std::env::temp_dir().join(format!("leonida-dstorage-direct-{}", std::process::id()));
        let file_bytes: Vec<u8> = (0..48u8).map(|b| b ^ 0x3C).collect();
        std::fs::write(&path, &file_bytes).unwrap();
        let file = Instance::create(
            Object::new("dstorage file", &FILE_VTABLE),
            File::new(std::fs::File::open(&path).unwrap(), Some(true), None),
        );
        let request = |offset: u64, source_size: u32, ptr: *mut u8| Request {
            options: 0,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: file.cast_const(),
            offset,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        for (offset, source_size, ok) in [(4u64, 40u32, true), (0, 0, true), (40, 16, false)] {
            let (handle, ptr) = mip_handle_with_buffer(64);
            // SAFETY: the buffer's 64 bytes, ours until the hold lands.
            unsafe { std::ptr::write_bytes(ptr, 0x5A, 64) };
            let into = leonida_gpu::mips::destination(ptr as usize, 64);
            assert!(matches!(into, Destination::Buffer(_)));
            let result = execute(&request(offset, source_size, ptr), Some(&into), None);
            let Destination::Buffer(hold) = &into else { unreachable!() };
            // SAFETY: as above.
            let bytes = unsafe { std::slice::from_raw_parts(ptr, 64) };
            let n = source_size as usize;
            if ok {
                assert!(matches!(result, Ok(Served::Plain)), "{offset} {source_size}");
                assert_eq!(hold.brought_said(), n);
                assert_eq!(bytes[..n], file_bytes[offset as usize..offset as usize + n]);
            } else {
                assert!(matches!(result, Err(END_OF_FILE)), "{offset} {source_size}");
                assert_eq!(hold.brought_said(), usize::MAX, "a failed read says nothing brought");
            }
            assert!(bytes[n..].iter().all(|&b| b == 0x5A), "nothing written past the request");
            // (Landed failed, as the test above: no change is to be made.)
            leonida_gpu::mips::landed(into, false);
            leonida_gpu::mips::release(handle);
        }
        release::<File>(file.cast());
        std::fs::remove_file(&path).unwrap();
    }

    /// Reads into mip buffers wait ahead of the lane only while it has room,
    /// and go into it, in the order they were enqueued, before any other
    /// command and at the submit: the lane takes the title's order, and is as
    /// full as before when it stops the title.
    #[test]
    fn reads_ahead_of_the_lane_keep_the_queues_order_and_its_room() {
        let _alone = alone_on_the_scheduler();
        let _one = mip_buffers();
        let scheduler = scheduler().unwrap();
        let q = queue_for_test();
        // SAFETY: the test holds its queue until `release`.
        let state = unsafe { &(*q).state };
        let source = [3u8; 64];
        let mut plain = [0u8; 64];
        let request = |tag: u64, destination: *mut u8| Request {
            options: MEMORY_SOURCE,
            destination: destination.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: source.as_ptr().cast(),
            offset: 0,
            source_size: 64,
            intermediate_size: 0,
            tag,
            name: std::ptr::null(),
        };
        let (handles, buffers): (Vec<u64>, Vec<*mut u8>) = (0..6)
            .map(|_| {
                let handle = leonida_gpu::mips::hand_out(&leonida_gpu::mips::Range {
                    kind: leonida_gpu::mips::Kind::Whole,
                    texinfo: 0x1000,
                    class: 0,
                    desc: [0; 14],
                    first: 0,
                    size: 64,
                    cpu_read: true,
                    shifted: false,
                    content: None,
                });
                (handle, leonida_gpu::mips::read_last_into(handle, 0, 64))
            })
            .unzip();
        let tags = || {
            let lanes = scheduler.lock();
            let lane = &lanes.lanes[&state.id];
            let waiting: Vec<u64> = lane
                .unsubmitted
                .iter()
                .map(|c| match c {
                    Command::Read(r, _) => r.tag,
                    Command::Status(_) => 0,
                })
                .collect();
            (waiting, state.ahead().commands.len())
        };
        // The first looks at the lane, of 8: 7 commands, of which it is one.
        enqueue_request(q, &request(1, buffers[0]));
        assert_eq!((tags(), state.ahead().room), ((vec![1], 0), 6));
        enqueue_request(q, &request(2, buffers[1]));
        enqueue_request(q, &request(3, buffers[2]));
        assert_eq!(tags(), (vec![1], 2), "the lane is not looked at");
        // A read of the title's memory goes behind them, and is said in flight;
        // a mip buffer is none of the title's memory.
        enqueue_request(q, &request(4, plain.as_mut_ptr()));
        assert_eq!((tags(), state.ahead().room), ((vec![1, 2, 3, 4], 0), 3));
        assert!(destination_in_flight(plain.as_ptr() as usize, 64));
        assert!(!destination_in_flight(buffers[1] as usize, 64));
        for (tag, &buffer) in (5..).zip(&buffers[3..]) {
            enqueue_request(q, &request(tag, buffer));
        }
        assert_eq!(tags(), (vec![1, 2, 3, 4], 3), "as many as there is room for, and no more");
        let array = status_array_for_test(1);
        // Full: the lane's commands go to the workers first, as before.
        enqueue_status(q, array, 0);
        submit(q);
        for _ in 0..2000 {
            if is_complete(array, 0) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(status_result(array, 0), S_OK);
        assert_eq!(plain, source);
        assert!(!destination_in_flight(plain.as_ptr() as usize, 64));
        for handle in handles {
            assert!(!leonida_gpu::mips::reads_pending(handle), "every read landed before the status was written");
            leonida_gpu::mips::release(handle);
        }
        release(q);
        release(array);
    }

    #[test]
    fn close_lane_releases_unsubmitted_mip_destinations() {
        let _alone = alone_on_the_scheduler();
        let _one = mip_buffers();
        let q = queue_for_test();
        let (handle, ptr) = mip_handle_with_buffer(64);
        let req = Request {
            options: MEMORY_SOURCE,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: std::ptr::null(),
            offset: 0,
            source_size: 64,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);
        close(q);

        assert!(
            !leonida_gpu::mips::reads_pending(handle),
            "closing a queue with an unsubmitted mip read must land it failed"
        );
        assert!(
            matches!(leonida_gpu::mips::destination(ptr as usize, 64), Destination::Title),
            "transient mip buffer must be removed after unsubmitted read is dropped"
        );
        leonida_gpu::mips::release(handle);
        release(q);
    }

    #[test]
    fn close_lane_releases_submitted_unstarted_mip_destinations() {
        let _alone = alone_on_the_scheduler();
        let _one = mip_buffers();
        let q = queue_for_test();
        let (handle, ptr) = mip_handle_with_buffer(64);
        let scheduler = scheduler().unwrap();

        // Reserve 1 byte of staging while submitting a read whose staging size
        // equals `lanes.staging`, so workers cannot start it before `close(q)`
        // drains `lane.reads` (without blocking other tests' 0-staging reads).
        let source_size = {
            let mut lanes = scheduler.lock();
            lanes.staged += 1;
            u32::try_from(lanes.staging.max(1)).unwrap_or(u32::MAX)
        };

        let req = Request {
            options: 0,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: std::ptr::null(),
            offset: 0,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);
        {
            let mut lanes = scheduler.lock();
            // SAFETY: test holds `q` until `release(q)`.
            let q_id = unsafe { (*q).state.id };
            lanes.submit(q_id);
            assert_eq!(lanes.lanes[&q_id].reads.len(), 1);
        }

        close(q);
        {
            let mut lanes = scheduler.lock();
            lanes.staged -= 1;
            scheduler.work.notify_all();
        }

        assert!(
            !leonida_gpu::mips::reads_pending(handle),
            "closing a queue with a submitted unstarted mip read must land it failed"
        );
        assert!(
            matches!(leonida_gpu::mips::destination(ptr as usize, 64), Destination::Title),
            "transient mip buffer must be removed after queued read is dropped"
        );
        leonida_gpu::mips::release(handle);
        release(q);
    }

    #[test]
    fn enqueue_on_closed_queue_releases_mip_destination() {
        let _alone = alone_on_the_scheduler();
        let _one = mip_buffers();
        let q = queue_for_test();
        close(q);

        let (handle, ptr) = mip_handle_with_buffer(64);
        let req = Request {
            options: MEMORY_SOURCE,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: std::ptr::null(),
            offset: 0,
            source_size: 64,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);

        assert!(
            !leonida_gpu::mips::reads_pending(handle),
            "enqueueing onto an already-closed queue must land the mip destination failed"
        );
        assert!(
            matches!(leonida_gpu::mips::destination(ptr as usize, 64), Destination::Title),
            "transient mip buffer must be removed when enqueue drops a read on a closed queue"
        );
        leonida_gpu::mips::release(handle);
        release(q);
    }

    fn open_file_for_test(path: &std::path::Path) -> *mut Instance<File> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut raw = std::ptr::null_mut();
        assert_eq!(open_file(std::ptr::null(), wide.as_ptr(), std::ptr::null(), &mut raw), S_OK);
        raw.cast()
    }

    #[test]
    fn file_read_completes_after_title_releases_file_handle() {
        let _alone = alone_on_the_scheduler();
        let path = std::env::temp_dir().join(format!("leonida-dstorage-file-addref-{}", std::process::id()));
        let expected: Vec<u8> = (0..64u8).map(|b| b.wrapping_mul(3).wrapping_add(7)).collect();
        std::fs::write(&path, &expected).unwrap();

        let file = open_file_for_test(&path);
        // SAFETY: newly created file with refcount 1.
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);

        let q = queue_for_test();
        let array = status_array_for_test(1);
        let mut out = [0u8; 32];
        let req = Request {
            options: 0,
            destination: out.as_mut_ptr().cast(),
            _page_offset: 0,
            destination_size: out.len() as u32,
            source: file.cast(),
            offset: 16,
            source_size: out.len() as u32,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);
        // SAFETY: queue now holds a second reference on `file`.
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 2);

        // Title drops its own reference immediately after enqueueing, before Submit.
        assert_eq!(release::<File>(file), 1);

        enqueue_status(q, array, 0);
        submit(q);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !is_complete(array, 0) {
            assert!(std::time::Instant::now() < deadline, "file read did not complete in time");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        assert_eq!(status_result(array, 0), S_OK);
        assert_eq!(&out[..], &expected[16..48]);
        // `open_file` opens without `FILE_SHARE_DELETE`; immediate removal proves
        // the worker released the last `IDStorageFile` reference and closed its
        // OS handles before publishing status completion.
        std::fs::remove_file(&path).unwrap();

        release(array);
        release(q);
    }

    #[test]
    fn closing_queue_and_closed_enqueue_release_file_reference() {
        let _alone = alone_on_the_scheduler();
        let path = std::env::temp_dir().join(format!("leonida-dstorage-file-close-{}", std::process::id()));
        std::fs::write(&path, [0x5Au8; 64]).unwrap();
        let file = open_file_for_test(&path);

        let make_req = |options: u64, source_size: u32| Request {
            options,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: source_size,
            source: file.cast(),
            offset: 0,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };

        // 1. Unsubmitted file read dropped by `close(q)` releases its reference.
        let q1 = queue_for_test();
        enqueue_request(q1, &make_req(0, 16));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 2);
        close(q1);
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
        release(q1);

        // 2. Submitted-but-unstarted file read dropped by `close(q)` releases its reference.
        let q2 = queue_for_test();
        let scheduler = scheduler().unwrap();
        let source_size = {
            let mut lanes = scheduler.lock();
            lanes.staged += 1;
            u32::try_from(lanes.staging.max(1)).unwrap_or(u32::MAX)
        };
        enqueue_request(q2, &make_req(0, source_size));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 2);
        {
            let mut lanes = scheduler.lock();
            // SAFETY: test holds `q2` until `release(q2)`.
            let q_id = unsafe { (*q2).state.id };
            lanes.submit(q_id);
            assert_eq!(lanes.lanes[&q_id].reads.len(), 1);
        }
        close(q2);
        {
            let mut lanes = scheduler.lock();
            lanes.staged -= 1;
            scheduler.work.notify_all();
        }
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
        release(q2);

        // 3. Enqueueing onto an already-closed queue releases its reference immediately.
        let q3 = queue_for_test();
        close(q3);
        enqueue_request(q3, &make_req(0, 16));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);

        // 4. Memory-source and unsupported-option requests do not touch `file`'s refcount.
        let q4 = queue_for_test();
        enqueue_request(q4, &make_req(MEMORY_SOURCE, 16));
        enqueue_request(q4, &make_req(PAGE_DESTINATION, 16));
        enqueue_request(q4, &make_req(1 << 23, 16));
        assert_eq!(unsafe { &*file }.refs.load(Ordering::Acquire), 1);
        close(q4);
        release(q3);
        release(q4);

        assert_eq!(release::<File>(file), 0);
        std::fs::remove_file(&path).unwrap();
    }
}

/// libdeflate (`LEONIDA_LIBDEFLATE`) against zlib-rs, the inflate it sits
/// in front of, on generated zlib streams: no game data.
#[cfg(test)]
mod inflate_tests {
    use super::*;

    /// Deterministic bytes of a few kinds: random, runs, text-like, and a
    /// mix with long-distance repeats.
    fn payload(kind: u32, len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            match kind {
                0 => out.push(next() as u8),
                1 => {
                    let (b, n) = (next() as u8 & 7, 1 + next() as usize % 300);
                    out.extend(std::iter::repeat_n(b, n));
                }
                2 => {
                    const WORDS: [&[u8]; 8] = [b"block ", b"texture ", b"mip ", b"0x1f ", b"stream\n", b"the ", b"of ", b"tile "];
                    out.extend_from_slice(WORDS[next() as usize % 8]);
                }
                _ => {
                    if out.len() > 64 && next() % 3 == 0 {
                        let back = 1 + next() as usize % out.len().min(32768);
                        let n = 3 + next() as usize % 258;
                        for _ in 0..n {
                            out.push(out[out.len() - back]);
                        }
                    } else {
                        out.push(next() as u8 & 0x3f);
                    }
                }
            }
        }
        out.truncate(len);
        out
    }

    /// zlib streams of `data` from both encoders at several levels (stored,
    /// fixed and dynamic blocks).
    fn streams(data: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for level in [0, 1, 6, 9] {
            let mut buf = vec![0; zlib_rs::compress_bound(data.len())];
            let (packed, rc) = zlib_rs::compress_slice(&mut buf, data, zlib_rs::DeflateConfig::new(level));
            assert_eq!(rc, zlib_rs::ReturnCode::Ok);
            out.push(packed.to_vec());
        }
        for level in [0, 1, 6, 12] {
            let mut c = libdeflater::Compressor::new(libdeflater::CompressionLvl::new(level).unwrap());
            let mut buf = vec![0; c.zlib_compress_bound(data.len())];
            let n = c.zlib_compress(data, &mut buf).unwrap();
            buf.truncate(n);
            out.push(buf);
        }
        out
    }

    /// What one input gave.
    #[derive(Default, Debug)]
    struct Count {
        same: usize,
        both_refuse: usize,
        /// libdeflate refused, zlib-rs inflated: zlib-rs serves it.
        fallback: usize,
    }

    fn check(input: &[u8], out_len: usize, what: &str, count: &mut Count) {
        let mut a = vec![0xa5u8; out_len];
        let ours = inflate_zlib_rs(input, &mut a);
        let mut b = vec![0x5au8; out_len];
        let theirs = inflate_libdeflate(input, &mut b);
        match (&ours, theirs) {
            (Ok(n), Some(m)) => {
                assert_eq!(*n, m, "{what}: sizes differ");
                assert!(a[..*n] == b[..m], "{what}: bytes differ");
                count.same += 1;
            }
            (Ok(_), None) => count.fallback += 1,
            (Err(_), None) => count.both_refuse += 1,
            (Err(e), Some(m)) => panic!("{what}: zlib-rs refuses ({e:#x}), libdeflate inflates {m} bytes"),
        }
        // The path the requests take gives zlib-rs's answer.
        let mut c = vec![0u8; out_len];
        let got = inflate_into(input, &mut c);
        assert_eq!(got, ours, "{what}: inflate_into is not zlib-rs");
        if let Ok(n) = got {
            assert!(c[..n] == a[..n], "{what}: inflate_into bytes");
        }
    }

    /// Byte for byte on valid streams (exact and larger destinations, a
    /// smaller one, trailing bytes after the stream) and on damaged ones
    /// (cut short, one bit flipped, raw deflate without the zlib header).
    #[test]
    fn libdeflate_inflates_as_zlib_rs() {
        let mut count = Count::default();
        let mut flip = 0x1234_5678u64;
        for kind in 0..4 {
            for (seed, len) in [(1, 0), (2, 1), (3, 100), (4, 4096), (5, 65536), (6, 300_000), (7, 1 << 20)] {
                let data = payload(kind, len, seed * 977 + u64::from(kind));
                for (s, stream) in streams(&data).into_iter().enumerate() {
                    let what = format!("kind {kind}, {len} bytes, stream {s}");
                    check(&stream, len, &format!("{what}, exact"), &mut count);
                    check(&stream, len + 4096, &format!("{what}, larger"), &mut count);
                    if len > 0 {
                        check(&stream, len - 1, &format!("{what}, one short"), &mut count);
                    }
                    let mut trailing = stream.clone();
                    trailing.extend([0x78, 0x9c, 0, 1, 2, 3]);
                    check(&trailing, len, &format!("{what}, trailing bytes"), &mut count);
                    check(&stream[..stream.len() - 1], len, &format!("{what}, cut by 1"), &mut count);
                    check(&stream[..stream.len() / 2], len, &format!("{what}, cut in half"), &mut count);
                    check(&stream[2..], len, &format!("{what}, raw deflate"), &mut count);
                    for k in 0..4 {
                        flip ^= flip << 13;
                        flip ^= flip >> 7;
                        flip ^= flip << 17;
                        let mut damaged = stream.clone();
                        let at = flip as usize % damaged.len();
                        damaged[at] ^= 1 << (flip >> 32) % 8;
                        check(&damaged, len, &format!("{what}, flipped {k}"), &mut count);
                    }
                }
            }
        }
        eprintln!("inflate parity: {count:?}");
        assert!(count.same > 500, "{count:?}");
    }

    /// Decoded MB/s of zlib-rs and libdeflate, one thread, on 64 KiB and
    /// 1 MiB chunks of mixed data at level 6:
    /// `cargo test --release -p leonida-hle --lib inflate_tests::bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench() {
        use std::hint::black_box;
        use std::time::Instant;
        for (kind, name) in [(3, "mixed"), (2, "text"), (0, "random")] {
            for chunk in [64 << 10, 1 << 20] {
                let data = payload(kind, chunk, 42);
                let mut buf = vec![0; zlib_rs::compress_bound(chunk)];
                let (packed, _) = zlib_rs::compress_slice(&mut buf, &data, zlib_rs::DeflateConfig::new(6));
                let packed = packed.to_vec();
                let reps = (64 << 20) / chunk;
                let mut out = vec![0u8; chunk];
                let mut time = |f: &mut dyn FnMut(&mut [u8]) -> usize| {
                    let mut best = f64::MAX;
                    for _ in 0..5 {
                        let at = Instant::now();
                        for _ in 0..reps {
                            assert_eq!(f(black_box(&mut out)), chunk);
                        }
                        best = best.min(at.elapsed().as_secs_f64());
                    }
                    (reps * chunk) as f64 / best / 1e6
                };
                let a = time(&mut |o| inflate_zlib_rs(black_box(&packed), o).unwrap());
                let b = time(&mut |o| inflate_libdeflate(black_box(&packed), o).unwrap());
                eprintln!(
                    "{name}, {} KiB chunks (ratio {:.2}): zlib-rs {a:.0} MB/s, libdeflate {b:.0} MB/s (x{:.2})",
                    chunk >> 10,
                    packed.len() as f64 / chunk as f64,
                    b / a
                );
            }
        }
    }
}
