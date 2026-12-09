//! The title's creations, locks and releases of buffers, heard for the buffer objects of the GPU layer
//! (`leonida_gpu` `wcheap`, `bufobj`; `LEONIDA_EVENT_MEMORY`): a detour of each function tells what it did and then
//! the function as it was runs (or has run). The loader does not know the GPU layer (`leonida-gpu` is above it):
//! its entries are given with [`set_sink`], by the crate that knows both.
//!
//! The build's hash and each function's first bytes are compared before anything is written; for any other build,
//! or with the switch off, nothing is placed. The events are told only when all the detours are in (the unlock and
//! the release end what the creation and the lock begin: without them an object would go stale).
//!
//! The fields the detours read are the buffer's header: its count at +8, its stride in the low 12 bits at +0xC, its
//! bind flags at +0xE, its mem_flags at +0x10 and its memory at +0x18; and the lock's pointer at +0, size at +0x18,
//! resource at +0x30 and mode at +0x3C.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::heap_layout::Function;

/// A buffer as the title's records give it.
#[derive(Clone, Copy, Debug)]
pub struct Resource {
    pub mem_flags: u16,
    pub bind: u16,
    pub memory: usize,
    /// count * stride.
    pub len: usize,
}

/// A title lock as it is at a call.
#[derive(Clone, Copy, Debug)]
pub struct Lock {
    pub ptr: usize,
    pub size: usize,
    pub mode: u8,
    pub resource: Option<Resource>,
}

/// Diagnostics: where the title keeps what the ring functions read of the calling thread, for the open-lock watch of
/// the two rings whose write lock stays open while the render side records and submits (`leonida_gpu` `wcheap`'s
/// `RingWatch`).
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, Debug)]
pub struct RingWatch {
    /// The slot of the thread's TLS array holding the title's static TLS block ([`crate::title_tls_index`]).
    pub tls_index: Option<u32>,
    /// The thread's flags byte in that block and the bits the ring functions test (set: the snapshot count, else
    /// the live one).
    pub flags_at: usize,
    pub flags_mask: u8,
    /// The live game tick count (a dword), and the pointer to the snapshot count, as addresses.
    pub live_counter: usize,
    pub snapshot_counter: usize,
}

/// The GPU layer's entries.
#[derive(Clone, Copy)]
pub struct Sink {
    pub creating: fn(bind: u16, mem_flags: u16, allocates: bool, initial_data: bool),
    pub created: fn(Resource, bool),
    pub created_borrowed: fn(Resource),
    pub create_ended: fn(bool),
    pub locked: fn(Lock),
    pub unlocking: fn(Lock),
    /// The calling thread enters the title's unlock with a lock of that mode, or (`None`) has left it: the texture
    /// events take the mode at the Unmap the function makes.
    pub unlock_mode: fn(Option<u8>),
    pub released: fn(memory: usize, cpu_kind: u8),
    /// The buffer object at that address is released, with its resource as it is then.
    pub buffer_releasing: fn(usize, Resource),
    pub ring_filling: fn(bool),
    pub object_rings_making: fn(bool),
    pub taken_rings_making: fn(bool),
    pub borrowed_releases_seen: fn(),
    /// Diagnostics: where the watched rings' thread state is read (told once).
    #[cfg(feature = "diagnostics")]
    pub watch_rings: fn(RingWatch),
    /// Diagnostics: a write lock on a watched ring opened: the image offset of its global, the ring, the member locked
    /// (`None`: not one of the members), the members' memory, their count and the ring's counter after the lock.
    #[cfg(feature = "diagnostics")]
    pub watched_ring_locked: fn(usize, usize, Option<u8>, [usize; 3], u8, u64),
}

static SINK: OnceLock<Sink> = OnceLock::new();
/// Whether every detour is in: until then (and for ever if one failed) the entries are not told.
static READY: AtomicBool = AtomicBool::new(false);

/// Sets the entries (once; a second call is ignored).
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
    told_borrowed();
    #[cfg(feature = "diagnostics")]
    told_watch();
}

/// Whether the write-combined heap's events are told: every detour they go with is in (the release, the unlock, the
/// ring fill, the lock and the creation are placed all or none, so a lock's event and a creation's are told together).
pub fn heard() -> bool {
    READY.load(Ordering::Acquire)
}

fn sink() -> Option<&'static Sink> {
    if READY.load(Ordering::Acquire) { SINK.get() } else { None }
}

/// The functions as they were, by the indices below.
static ORIGINALS: [AtomicUsize; 7] = [const { AtomicUsize::new(0) }; 7];
const RELEASE_PARTS: usize = 0;
const UNLOCK: usize = 1;
const RING_FILL: usize = 2;
const LOCK: usize = 3;
const CREATE: usize = 4;
const OBJECT_RING: usize = 5;
const BUFFER_RELEASE: usize = 6;

fn original<T>(row: usize) -> T
where
    T: Copy,
{
    // SAFETY: the function as it was, stored before its detour was written; `T` is a function pointer.
    unsafe { std::mem::transmute_copy(&ORIGINALS[row].load(Ordering::Acquire)) }
}

/// A buffer's header, as the events need it.
///
/// # Safety
/// `resource` is a buffer object the title passed to one of its functions, alive for the call.
pub unsafe fn resource_at(resource: *const u8) -> Resource {
    // SAFETY: by the contract, the object's header.
    unsafe {
        let count = resource.add(8).cast::<u32>().read_unaligned() as usize;
        let stride = (resource.add(0xC).cast::<u16>().read_unaligned() & 0xFFF) as usize;
        Resource {
            mem_flags: resource.add(0x10).cast::<u16>().read_unaligned(),
            bind: resource.add(0xE).cast::<u16>().read_unaligned(),
            memory: resource.add(0x18).cast::<u64>().read_unaligned() as usize,
            len: count * stride,
        }
    }
}

/// A title lock as it is now.
///
/// # Safety
/// `lock` is a lock the title passed to one of its functions, alive for the call; its resource, if not null, is
/// alive too.
pub unsafe fn lock_at(lock: *const u8) -> Lock {
    // SAFETY: by the contract, the lock's 64 bytes and its resource.
    unsafe {
        let resource = lock.add(0x30).cast::<u64>().read_unaligned() as *const u8;
        Lock {
            ptr: lock.cast::<u64>().read_unaligned() as usize,
            size: lock.add(0x18).cast::<u32>().read_unaligned() as usize,
            mode: lock.add(0x3C).read(),
            resource: (!resource.is_null()).then(|| resource_at(resource)),
        }
    }
}

/// In place of the buffer's creation `(buf, init) -> byte`: its entry tells the class what is made (the bind and
/// mem_flags are set before the call; `init`'s +0x10 is the memory to make the buffer at, 0 to allocate, and its +0
/// the source of initial data), then the function runs and its result is told.
extern "system" fn create(buf: usize, init: usize) -> u64 {
    let f: extern "system" fn(usize, usize) -> u64 = original(CREATE);
    let Some(s) = sink() else { return f(buf, init) };
    let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
    // SAFETY: the buffer the title passed, alive for this call, and its initial data if not null.
    let (allocates, data) =
        if init == 0 { (true, false) } else { unsafe { (((init + 0x10) as *const u64).read_unaligned() == 0, (init as *const u64).read_unaligned() != 0) } };
    // SAFETY: as above.
    let before = unsafe { resource_at(buf as *const u8) };
    (s.creating)(before.bind, before.mem_flags, allocates, data);
    drop(_ours);
    let result = f(buf, init);
    let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
    let ok = result & 0xFF != 0;
    if ok {
        // SAFETY: as above.
        let resource = unsafe { resource_at(buf as *const u8) };
        if allocates {
            (s.created)(resource, data);
        } else {
            (s.created_borrowed)(resource);
        }
    }
    (s.create_ended)(ok);
    result
}

/// In place of the title's lock `(lock) -> byte`: the function runs, then a lock that succeeded is told.
extern "system" fn lock(lock: *mut u8) -> u64 {
    let f: extern "system" fn(*mut u8) -> u64 = original(LOCK);
    let result = f(lock);
    if result & 0xFF != 0
        && let Some(s) = sink()
    {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        // SAFETY: the lock the title passed, alive for this call.
        (s.locked)(unsafe { lock_at(lock) });
    }
    result
}

/// In place of the title's unlock `(lock)`: the end of the write window is told, then the function runs with the
/// lock's mode left for the Unmap it makes (the texture events take it there: the lock never passes the mode to the
/// API), and the mode is taken back after it.
extern "system" fn unlock(lock: *mut u8) -> u64 {
    let f: extern "system" fn(*mut u8) -> u64 = original(UNLOCK);
    let Some(s) = sink() else { return f(lock) };
    // SAFETY: the lock the title passed, alive for this call.
    let l = unsafe { lock_at(lock) };
    {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        (s.unlocking)(l);
        (s.unlock_mode)(Some(l.mode));
    }
    let result = f(lock);
    (s.unlock_mode)(None);
    result
}

/// In place of the release of a buffer's memory `(parts)`: the memory is told released, then the function gives it
/// back.
extern "system" fn release_parts(parts: *const u8) -> u64 {
    if let Some(s) = sink() {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        // SAFETY: the parts record the title passed, alive for this call.
        let (memory, cpu_kind) = unsafe { (parts.add(0x18).cast::<u64>().read_unaligned() as usize, parts.add(0x10).read()) };
        (s.released)(memory, cpu_kind);
    }
    let f: extern "system" fn(*const u8) -> u64 = original(RELEASE_PARTS);
    f(parts)
}

/// In place of the title's buffer release `(buffer)`: a buffer on borrowed memory is told released (one that owns
/// its memory is told by the release of the parts, which this calls) and a buffer over streamed memory ended, its
/// piece with it (`leonida_gpu::pieces`: this is where the title ends a buffer object's resource, from every class's
/// destructor and for an object it makes again); then the function runs.
extern "system" fn buffer_release(buffer: *const u8) -> u64 {
    if let Some(s) = sink() {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        // SAFETY: the buffer the title passed, alive for this call.
        (s.buffer_releasing)(buffer as usize, unsafe { resource_at(buffer) });
    }
    let f: extern "system" fn(*const u8) -> u64 = original(BUFFER_RELEASE);
    f(buffer)
}

/// In place of the ring fill `(ring, flags, factory) -> byte`: the buffers created while it runs on this thread are
/// ring members.
extern "system" fn ring_fill(ring: *mut u8, flags: u32, factory: *const u8) -> u64 {
    let f: extern "system" fn(*mut u8, u32, *const u8) -> u64 = original(RING_FILL);
    let Some(s) = sink() else { return f(ring, flags, factory) };
    (s.ring_filling)(true);
    let result = f(ring, flags, factory);
    (s.ring_filling)(false);
    result
}

/// In place of the creation of the rings whose members are buffer objects despite their bind (at most three
/// arguments; the four argument registers are passed as found).
extern "system" fn object_ring(a: u64, b: u64, c: u64, d: u64) -> u64 {
    let f: extern "system" fn(u64, u64, u64, u64) -> u64 = original(OBJECT_RING);
    let Some(s) = sink() else { return f(a, b, c, d) };
    (s.object_rings_making)(true);
    let result = f(a, b, c, d);
    (s.object_rings_making)(false);
    result
}

/// The creations of rings whose members the GPU owns, as they were, by their index in [`TAKEN_RINGS`].
static TAKEN_ORIGINALS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

/// In place of function `N` of those that make rings whose members the GPU owns (at most three arguments; the four
/// argument registers are passed as found): the ring members with a GPU-write bind made while it runs on this
/// thread are taken.
extern "system" fn taken_ring<const N: usize>(a: u64, b: u64, c: u64, d: u64) -> u64 {
    // SAFETY: the function as it was, stored before its detour was written; a function pointer.
    let f: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(TAKEN_ORIGINALS[N].load(Ordering::Acquire)) };
    let Some(s) = sink() else { return f(a, b, c, d) };
    (s.taken_rings_making)(true);
    let result = f(a, b, c, d);
    (s.taken_rings_making)(false);
    result
}

/// The build 1.0.2.1 creations of rings whose members the GPU owns (the shallow-water simulation's rings, the
/// ray-tracing instance rings, two rings of the unordered-access ring creator and one more): RVA and first bytes.
/// Not needed to be correct, only to be complete: without one, its rings' members stay mirrored.
const TAKEN_RINGS: [Function; 4] = [
    Function { rva: 0x5D1_58A0, entry: &[0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x80, 0x00, 0x00, 0x00], rip_relative: &[] },
    Function { rva: 0x22_C990, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54], rip_relative: &[] },
    Function { rva: 0x15E_1170, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x60], rip_relative: &[] },
    Function { rva: 0xCB_C970, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x50], rip_relative: &[] },
];

/// Diagnostics: the build 1.0.2.1 ring lock `(ring, lock) -> byte` (it sets the lock's resource to the ring's member
/// for this frame and mode 2, then goes on into the title's lock), detoured for the open-lock watch of the rings below.
#[cfg(feature = "diagnostics")]
const RING_LOCK: Function = Function { rva: 0x512_1550, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] };

/// Diagnostics: the build 1.0.2.1 rings whose write lock stays open while the render side records and submits, and
/// what the ring functions read of the calling thread to choose a member (image offsets).
#[cfg(feature = "diagnostics")]
struct WatchedRings {
    /// The globals that hold them (a ring: members +0, flags +0x18, counter +0x20).
    rings: [usize; 2],
    /// The thread's flags byte in the title's static TLS block, and the bits tested: set, the snapshot count is used,
    /// else the live one.
    thread_flags: usize,
    thread_mask: u8,
    /// The live game tick count (a dword) and the pointer to the snapshot count.
    live_counter: usize,
    snapshot_counter: usize,
}

/// Diagnostics: the per-entity slots' ring and the fire voxel records' ring, and the frame counters.
#[cfg(feature = "diagnostics")]
const WATCHED_RINGS: WatchedRings = WatchedRings {
    rings: [0x7BE_0328, 0xAB5_6208],
    thread_flags: 0x12D8,
    thread_mask: 6,
    live_counter: 0xABC_E29C,
    snapshot_counter: 0xABC_E2A8,
};

/// The build 1.0.2.1 functions: RVA and first bytes, as the table of the heap events (`heap_layout`) keeps its own.
const TABLE: [(&str, Function, usize); 7] = [
    (
        "the release of a buffer's memory",
        Function { rva: 0x4FA_FE10, entry: &[0x56, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
        RELEASE_PARTS,
    ),
    (
        "the unlock",
        Function { rva: 0x4E8_ABE0, entry: &[0x49, 0x89, 0xC8, 0x48, 0x8B, 0x49, 0x10], rip_relative: &[] },
        UNLOCK,
    ),
    (
        "the ring fill",
        Function { rva: 0x249_59D0, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54], rip_relative: &[] },
        RING_FILL,
    ),
    (
        "the lock",
        Function { rva: 0x512_1690, entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55], rip_relative: &[] },
        LOCK,
    ),
    (
        "the creation of a buffer",
        Function { rva: 0x006_DC20, entry: &[0x41, 0x57, 0x41, 0x56, 0x56], rip_relative: &[] },
        CREATE,
    ),
    (
        "the creation of the object rings",
        Function { rva: 0xCB_BFE0, entry: &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x58], rip_relative: &[] },
        OBJECT_RING,
    ),
    (
        "the release of a buffer",
        Function { rva: 0x4FA_FDB0, entry: &[0x56, 0x48, 0x83, 0xEC, 0x40], rip_relative: &[] },
        BUFFER_RELEASE,
    ),
];

/// Detours the creations, locks and releases of buffers in the image at `base`, when `LEONIDA_EVENT_MEMORY` asks
/// and the build is 1.0.2.1, and tells the GPU layer when all are in. The release of a buffer on borrowed memory
/// is optional (without it no such buffer is registered). Returns whether all the others are in.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !crate::heap_events::asked() || !crate::hooks::is_build_1_0_2_1(hash) {
        return false;
    }
    let hooks = [
        release_parts as *const () as usize,
        unlock as *const () as usize,
        ring_fill as *const () as usize,
        lock as *const () as usize,
        create as *const () as usize,
        object_ring as *const () as usize,
        buffer_release as *const () as usize,
    ];
    let mut placed = 0;
    let mut missing: Vec<&'static str> = Vec::new();
    for (i, ((name, f, row), hook)) in TABLE.iter().zip(hooks).enumerate() {
        // The creation and the lock are replaced whole by the pieces' front end, which tells these events itself
        // ([`told_creating`] and the others below): no detour of the same entries.
        if matches!(*row, LOCK | CREATE) && crate::event_textures::placed() {
            tracing::debug!("hook: {name} is the pieces' replacement, which tells its events (buffer objects)");
            placed += 1;
            continue;
        }
        // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet.
        match unsafe { crate::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, &ORIGINALS[*row]) } {
            Ok(()) => {
                tracing::debug!("hook: {name} at title+{:#x} (buffer objects)", f.rva);
                placed += 1;
                if i == 6 {
                    BORROWED_SEEN.store(true, Ordering::Release);
                }
            }
            Err(e) => {
                tracing::warn!("hook {name} at title+{:#x} not placed: {e}; the buffer objects are not kept (LEONIDA_EVENT_MEMORY)", f.rva);
                // The ends go first, then what begins: a failure among the first five stops the rest and nothing
                // is told. The object rings and the release of a buffer on borrowed memory are not needed to be
                // correct, only to be complete.
                missing.push(name);
                if i < 5 {
                    crate::event_hooks::record(crate::event_hooks::Group::BufferObjects, placed, missing);
                    return false;
                }
            }
        }
    }
    let taken_hooks = [
        taken_ring::<0> as *const () as usize,
        taken_ring::<1> as *const () as usize,
        taken_ring::<2> as *const () as usize,
        taken_ring::<3> as *const () as usize,
    ];
    for ((f, hook), original) in TAKEN_RINGS.iter().zip(taken_hooks).zip(&TAKEN_ORIGINALS) {
        // SAFETY: as above.
        match unsafe { crate::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, original) } {
            Ok(()) => {
                tracing::debug!("hook: a creation of taken rings at title+{:#x} (buffer objects)", f.rva);
                placed += 1;
            }
            Err(e) => {
                tracing::warn!("hook: a creation of taken rings at title+{:#x} not placed: {e}; its rings' members are mirrored", f.rva);
                missing.push("a creation of taken rings");
            }
        }
    }
    crate::event_hooks::record(crate::event_hooks::Group::BufferObjects, placed, missing);
    // SAFETY: as above.
    #[cfg(feature = "diagnostics")]
    unsafe {
        place_ring_watch(base)
    };
    READY.store(true, Ordering::Release);
    tracing::info!("LEONIDA_EVENT_MEMORY: the title's creations, locks and releases of buffers are heard (buffer objects)");
    // The sink is given when the runtime's modules are made, after the image is loaded: told then if not yet.
    told_borrowed();
    #[cfg(feature = "diagnostics")]
    told_watch();
    true
}

/// Diagnostics: the ring lock as it was.
#[cfg(feature = "diagnostics")]
static RING_LOCK_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Diagnostics: the watched rings, where their globals are and their offsets in the image (their names).
#[cfg(feature = "diagnostics")]
static WATCHED: [(AtomicUsize, AtomicUsize); 2] = [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 2];
/// Diagnostics: where the watched rings' thread state is read, once the detours are placed.
#[cfg(feature = "diagnostics")]
static WATCH: OnceLock<RingWatch> = OnceLock::new();

/// Diagnostics: the open-lock watch's rings and thread state in the image at `base`, and its detour of the ring lock
/// (not needed: without it the watched rings' line is empty).
///
/// # Safety
/// As [`place`]'s.
#[cfg(feature = "diagnostics")]
unsafe fn place_ring_watch(base: usize) {
    note_ring_watch(base);
    let f = &RING_LOCK;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet.
    match unsafe { crate::detour::detour(base + f.rva, f.entry, f.rip_relative, ring_locked as *const () as usize, &RING_LOCK_ORIGINAL) } {
        Ok(()) => tracing::debug!("hook: the ring lock at title+{:#x} (buffer objects, diagnostics)", f.rva),
        Err(e) => tracing::debug!(
            "hook: the ring lock at title+{:#x} not placed: {e}; the watched rings' line is empty (buffer objects, diagnostics)",
            f.rva
        ),
    }
}

/// Diagnostics: where the watched rings' globals are in the image at `base`, with their names (their offsets), and
/// where their thread state is read.
#[cfg(feature = "diagnostics")]
fn note_ring_watch(base: usize) {
    for ((global, name), &rva) in WATCHED.iter().zip(&WATCHED_RINGS.rings) {
        global.store(base + rva, Ordering::Relaxed);
        name.store(rva, Ordering::Relaxed);
    }
    let _ = WATCH.set(RingWatch {
        tls_index: crate::title_tls_index(),
        flags_at: WATCHED_RINGS.thread_flags,
        flags_mask: WATCHED_RINGS.thread_mask,
        live_counter: base + WATCHED_RINGS.live_counter,
        snapshot_counter: base + WATCHED_RINGS.snapshot_counter,
    });
}

/// Diagnostics: tells the layer where the watched rings' thread state is, once both it and the sink are there.
#[cfg(feature = "diagnostics")]
fn told_watch() {
    static TOLD: AtomicBool = AtomicBool::new(false);
    if let Some(watch) = WATCH.get()
        && let Some(s) = SINK.get()
        && !TOLD.swap(true, Ordering::AcqRel)
    {
        (s.watch_rings)(*watch);
    }
}

/// Diagnostics: in place of the ring lock `(ring, lock) -> byte`: the function (which goes on into the title's lock,
/// detoured above), then a lock of a watched ring that succeeded is told to the open-lock watch.
#[cfg(feature = "diagnostics")]
extern "system" fn ring_locked(ring: usize, lock: *mut u8) -> u64 {
    // SAFETY: the function as it was, stored before its detour was written; two arguments.
    let f: extern "system" fn(usize, *mut u8) -> u64 = unsafe { std::mem::transmute(RING_LOCK_ORIGINAL.load(Ordering::Acquire)) };
    // SAFETY: the ring and the lock the title passed, alive for this call, and the ring lock as it was.
    unsafe { ring_locked_with(f, sink(), ring, lock) }
}

/// Diagnostics: [`ring_locked`] with the ring lock as it was, `f`, and the layer's entries, `s` (`None`: not told).
///
/// # Safety
/// `f` is the ring lock (or does what it does), and `ring` and `lock` are a ring and a lock as [`ring_lock_at`] reads
/// them, alive for the call; the watched rings' globals are readable.
#[cfg(feature = "diagnostics")]
unsafe fn ring_locked_with(f: extern "system" fn(usize, *mut u8) -> u64, s: Option<&Sink>, ring: usize, lock: *mut u8) -> u64 {
    let result = f(ring, lock);
    if result & 0xFF != 0
        && let Some(s) = s
    {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        for (global, name) in &WATCHED {
            let global = global.load(Ordering::Relaxed);
            // SAFETY: the title's global, eight bytes in its mapped image.
            if global == 0 || unsafe { (global as *const usize).read_volatile() } != ring {
                continue;
            }
            // SAFETY: the ring the title locked and the lock it passed, alive for this call.
            let (member, members, count, counter) = unsafe { ring_lock_at(ring as *const u8, lock) };
            (s.watched_ring_locked)(name.load(Ordering::Relaxed), ring, member, members, count, counter);
            break;
        }
    }
    result
}

/// Diagnostics: a ring and a lock of it that succeeded, as the open-lock watch needs them: the member locked (`None`:
/// the lock's resource is none of them), the members' memory, their count (three with bit 1 of the ring's flags, else
/// two) and the ring's counter.
///
/// # Safety
/// `ring` is a ring object (members +0, +8, +0x10; flags +0x18; counter +0x20) whose non-null members are buffers
/// (memory +0x18), and `lock` a lock (resource +0x30), all alive for the call.
#[cfg(feature = "diagnostics")]
unsafe fn ring_lock_at(ring: *const u8, lock: *const u8) -> (Option<u8>, [usize; 3], u8, u64) {
    // SAFETY: by the contract, the ring's members, flags and counter, the lock's resource and each member's memory.
    unsafe {
        let count: u8 = if ring.add(0x18).cast::<u32>().read_unaligned() & 2 != 0 { 3 } else { 2 };
        let resource = lock.add(0x30).cast::<usize>().read_unaligned();
        let mut members = [0usize; 3];
        let mut member = None;
        for i in 0..count as usize {
            let buffer = ring.add(8 * i).cast::<usize>().read_unaligned();
            if buffer != 0 {
                members[i] = (buffer as *const u8).add(0x18).cast::<usize>().read_unaligned();
            }
            if buffer == resource {
                member = Some(i as u8);
            }
        }
        let counter = ring.add(0x20).cast::<u64>().read_unaligned();
        (member, members, count, counter)
    }
}

/// What the pieces' replacement of the buffer's creation tells (it is not detoured with the texture block placed): the
/// entry of the creation, before the function's own lines.
pub fn told_creating(bind: u16, mem_flags: u16, allocates: bool, initial_data: bool) {
    if let Some(s) = sink() {
        (s.creating)(bind, mem_flags, allocates, initial_data);
    }
}

/// What the replacement tells at the end of a creation that succeeded: the buffer made over memory of its own
/// (`own_memory`, with `initial_data`) or over memory it was given.
pub fn told_created(resource: Resource, own_memory: bool, initial_data: bool) {
    if let Some(s) = sink() {
        if own_memory {
            (s.created)(resource, initial_data);
        } else {
            (s.created_borrowed)(resource);
        }
    }
}

/// What the replacement tells at the end of every creation, whether it succeeded or not.
pub fn told_create_ended(ok: bool) {
    if let Some(s) = sink() {
        (s.create_ended)(ok);
    }
}

/// What the replacement of the lock tells when the lock succeeded.
pub fn told_locked(lock: Lock) {
    if let Some(s) = sink() {
        (s.locked)(lock);
    }
}

/// Whether the release of a buffer on borrowed memory was detoured.
static BORROWED_SEEN: AtomicBool = AtomicBool::new(false);

/// Tells the layer that the release of a buffer on borrowed memory is seen, once both it and the sink are there.
fn told_borrowed() {
    static TOLD: AtomicBool = AtomicBool::new(false);
    if BORROWED_SEEN.load(Ordering::Acquire)
        && let Some(s) = SINK.get()
        && !TOLD.swap(true, Ordering::AcqRel)
    {
        (s.borrowed_releases_seen)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(count: u32, stride: u16, bind: u16, mem_flags: u16, memory: u64) -> [u8; 0x40] {
        let mut b = [0u8; 0x40];
        b[8..12].copy_from_slice(&count.to_le_bytes());
        // The stride's low 12 bits; the high bits are another field.
        b[0xC..0xE].copy_from_slice(&(stride | 0x3000).to_le_bytes());
        b[0xE..0x10].copy_from_slice(&bind.to_le_bytes());
        b[0x10..0x12].copy_from_slice(&mem_flags.to_le_bytes());
        b[0x18..0x20].copy_from_slice(&memory.to_le_bytes());
        b
    }

    #[test]
    fn a_buffers_header_is_read_as_the_title_lays_it_out() {
        let b = buffer(100, 0x20, 0x8, 0x5, 0x1234_5000);
        // SAFETY: a 0x40-byte header.
        let r = unsafe { resource_at(b.as_ptr()) };
        assert_eq!((r.mem_flags, r.bind, r.memory, r.len), (5, 8, 0x1234_5000, 3200));
    }

    #[test]
    fn a_lock_names_its_resource_pointer_size_and_mode() {
        let b = buffer(4, 16, 0x8, 0x4, 0x9000);
        let mut lock = [0u8; 0x40];
        lock[0..8].copy_from_slice(&0x9010u64.to_le_bytes());
        lock[0x18..0x1C].copy_from_slice(&64u32.to_le_bytes());
        lock[0x30..0x38].copy_from_slice(&(b.as_ptr() as u64).to_le_bytes());
        lock[0x3C] = 2;
        // SAFETY: a 0x40-byte lock whose resource is `b`.
        let l = unsafe { lock_at(lock.as_ptr()) };
        assert_eq!((l.ptr, l.size, l.mode), (0x9010, 64, 2));
        assert_eq!(l.resource.map(|r| (r.memory, r.len)), Some((0x9000, 64)));
        lock[0x30..0x38].fill(0);
        // SAFETY: as above, with no resource.
        assert!(unsafe { lock_at(lock.as_ptr()) }.resource.is_none());
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_ring_lock_names_the_member_locked_its_members_and_the_counter() {
        let first = buffer(4, 16, 0x8, 0x4, 0xA000);
        let second = buffer(4, 16, 0x8, 0x4, 0xB000);
        let third = buffer(4, 16, 0x8, 0x4, 0xC000);
        let mut ring = [0u8; 0x28];
        ring[0..8].copy_from_slice(&(first.as_ptr() as u64).to_le_bytes());
        ring[8..0x10].copy_from_slice(&(second.as_ptr() as u64).to_le_bytes());
        ring[0x10..0x18].copy_from_slice(&(third.as_ptr() as u64).to_le_bytes());
        ring[0x20..0x28].copy_from_slice(&((9u64 << 32) | 3).to_le_bytes());
        let mut lock = [0u8; 0x40];
        lock[0x30..0x38].copy_from_slice(&(second.as_ptr() as u64).to_le_bytes());
        // Two members (bit 1 of the flags clear): the third is not read.
        // SAFETY: a ring whose members are the buffers above, and a lock on the second.
        let (member, members, count, counter) = unsafe { ring_lock_at(ring.as_ptr(), lock.as_ptr()) };
        assert_eq!((member, members, count, counter), (Some(1), [0xA000, 0xB000, 0], 2, (9 << 32) | 3));
        // Three members.
        ring[0x18..0x1C].copy_from_slice(&2u32.to_le_bytes());
        lock[0x30..0x38].copy_from_slice(&(third.as_ptr() as u64).to_le_bytes());
        // SAFETY: as above.
        let (member, members, count, _) = unsafe { ring_lock_at(ring.as_ptr(), lock.as_ptr()) };
        assert_eq!((member, members, count), (Some(2), [0xA000, 0xB000, 0xC000], 3));
        // A lock whose resource is no member, and a null member.
        lock[0x30..0x38].fill(0xEE);
        ring[8..0x10].fill(0);
        // SAFETY: as above, the second member null.
        let (member, members, _, _) = unsafe { ring_lock_at(ring.as_ptr(), lock.as_ptr()) };
        assert_eq!((member, members), (None, [0xA000, 0, 0xC000]));
    }

    /// What the test sink was told of the ring watch: the watches, and the locks of watched rings (name, ring,
    /// member, members, count, counter).
    #[cfg(feature = "diagnostics")]
    type Told = (Vec<RingWatch>, Vec<(usize, usize, Option<u8>, [usize; 3], u8, u64)>);
    #[cfg(feature = "diagnostics")]
    static TOLD: std::sync::Mutex<Told> = std::sync::Mutex::new((Vec::new(), Vec::new()));

    /// Entries that tell the ring watch's to [`TOLD`] and do nothing else.
    #[cfg(feature = "diagnostics")]
    fn test_sink() -> Sink {
        Sink {
            creating: |_, _, _, _| {},
            created: |_, _| {},
            created_borrowed: |_| {},
            create_ended: |_| {},
            locked: |_| {},
            unlocking: |_| {},
            unlock_mode: |_| {},
            released: |_, _| {},
            buffer_releasing: |_, _| {},
            ring_filling: |_| {},
            object_rings_making: |_| {},
            taken_rings_making: |_| {},
            borrowed_releases_seen: || {},
            watch_rings: |w| TOLD.lock().unwrap().0.push(w),
            watched_ring_locked: |name, ring, member, members, count, counter| {
                TOLD.lock().unwrap().1.push((name, ring, member, members, count, counter))
            },
        }
    }

    /// The test's first watched ring's global: holds the ring the tests lock.
    #[cfg(feature = "diagnostics")]
    static RING_GLOBAL: AtomicUsize = AtomicUsize::new(0);

    /// The image base at which the first watched ring's global is [`RING_GLOBAL`] (every test that places the watch
    /// gives this one, the watch being placed once per process).
    #[cfg(feature = "diagnostics")]
    fn test_base() -> usize {
        &RING_GLOBAL as *const AtomicUsize as usize - WATCHED_RINGS.rings[0]
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_watch_is_placed_from_the_table_at_the_images_base() {
        let base = test_base();
        note_ring_watch(base);
        let globals: Vec<(usize, usize)> =
            WATCHED.iter().map(|(g, n)| (g.load(Ordering::Relaxed), n.load(Ordering::Relaxed))).collect();
        assert_eq!(globals, vec![(base + 0x7BE_0328, 0x7BE_0328), (base + 0xAB5_6208, 0xAB5_6208)]);
        let w = WATCH.get().expect("the watch");
        assert_eq!(
            (w.tls_index, w.flags_at, w.flags_mask, w.live_counter, w.snapshot_counter),
            (crate::title_tls_index(), 0x12D8, 6, base + 0xABC_E29C, base + 0xABC_E2A8)
        );
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_watched_rings_lock_that_succeeded_is_told_with_its_member() {
        extern "system" fn succeeded(_: usize, _: *mut u8) -> u64 {
            0x101
        }
        extern "system" fn failed(_: usize, _: *mut u8) -> u64 {
            0x100
        }
        note_ring_watch(test_base());
        let first = buffer(4, 16, 0x8, 0x4, 0xA000);
        let second = buffer(4, 16, 0x8, 0x4, 0xB000);
        let mut ring = [0u8; 0x28];
        ring[0..8].copy_from_slice(&(first.as_ptr() as u64).to_le_bytes());
        ring[8..0x10].copy_from_slice(&(second.as_ptr() as u64).to_le_bytes());
        ring[0x20..0x28].copy_from_slice(&7u64.to_le_bytes());
        let mut lock = [0u8; 0x40];
        lock[0x30..0x38].copy_from_slice(&(second.as_ptr() as u64).to_le_bytes());
        let at = ring.as_ptr() as usize;
        RING_GLOBAL.store(at, Ordering::Relaxed);
        let sink = test_sink();
        let told = || TOLD.lock().unwrap().1.iter().filter(|t| t.1 == at).count();
        // SAFETY: a ring whose members are the buffers above, a lock on the second, the watched rings' first global
        // holding the ring (the second is not read: the first matches).
        unsafe {
            assert_eq!(ring_locked_with(failed, Some(&sink), at, lock.as_mut_ptr()), 0x100);
            assert_eq!(told(), 0, "a lock that failed");
            assert_eq!(ring_locked_with(succeeded, None, at, lock.as_mut_ptr()), 0x101);
            assert_eq!(told(), 0, "no entries yet");
            assert_eq!(ring_locked_with(succeeded, Some(&sink), at, lock.as_mut_ptr()), 0x101);
        }
        let mine: Vec<_> = TOLD.lock().unwrap().1.iter().filter(|t| t.1 == at).copied().collect();
        assert_eq!(mine, vec![(0x7BE_0328, at, Some(1), [0xA000, 0xB000, 0], 2, 7)]);
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_watch_is_told_once_when_the_sink_comes_after_it() {
        note_ring_watch(test_base());
        set_sink(test_sink());
        let watches = || TOLD.lock().unwrap().0.iter().map(|w| w.live_counter).collect::<Vec<usize>>();
        assert_eq!(watches(), vec![test_base() + 0xABC_E29C], "told when the sink came");
        told_watch();
        assert_eq!(watches(), vec![test_base() + 0xABC_E29C], "and only once");
    }

    #[test]
    fn nothing_is_told_before_every_detour_is_in() {
        assert!(sink().is_none());
    }
}
