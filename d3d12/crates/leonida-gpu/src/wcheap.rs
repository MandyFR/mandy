//! The title's write-combined and coherent heaps: what its creations, locks and releases of buffers say, heard
//! for the buffer objects of `crate::event_bufobj` (`LEONIDA_EVENT_MEMORY`). The title's own functions are detoured by the
//! loader and tell these entries.
//!
//! **What the title says.** A buffer lies in the write-combined heap when its creator's cpu_kind (mem_flags & 3)
//! is 0 or 1 and the creation allocated its memory (mem_flags bit 2 says so). Every CPU write to such a buffer the
//! analysis found is inside a window that ends at the title's unlock: a ring's write lock or a lock window, or the
//! initial-data copy inside the creation. The unlock carries the whole locked range (the lock's pointer and size,
//! the whole buffer); its written range is never set. A buffer's memory goes back to the heap through a release
//! that names it.
//!
//! **What is done with it.** A creation ([`creating`] at its entry, [`created`] at its return) registers the
//! buffer as an object of the class if the rule of `crate::event_bufobj::decide` holds. A write lock on an object is
//! noted open ([`locked`]); its unlock ([`unlocking`]) sends the whole object up (`crate::objfeed`), whether the
//! opening was seen or not; a read lock takes it out of the class. A release ([`released`], [`buffer_releasing`])
//! takes it out of the registry.
//!
//! **Buffers the GPU writes.** A buffer the creation allocates in the write-combined heap with the unordered-access
//! bind (0x80) or a copy-destination bind (0x104, 0x108), that is not a readback ring (bit 2 of the GPU's kind,
//! `(mem_flags >> 3) & 2`) and not a ring member (made inside the title's ring fill, through which every buffer ring
//! makes its members, whatever their bind), is the GPU's from its creation to its release (`crate::regions::take`):
//! its host copy is a buffer in the card's memory that nothing refreshes, snapshots, compares or writes back. So are
//! the members with that bind of the rings made inside the four functions of [`taken_rings_making`] (the shallow-water
//! simulation's two rings, the ray-tracing scene objects' instance rings, and rings the CPU writes under the ring
//! lock and unlocks before the work that reads them is recorded, which shaders rewrite in place and no CPU code
//! reads). The members of the rings made inside [`object_rings_making`]'s functions are buffer objects of
//! `crate::event_bufobj`'s class, their copy-destination bind notwithstanding. A buffer is taken where the layer
//! registers its resource, inside the title's creation ([`creating`] at its entry, [`registering`] from
//! `crate::shadow::register`), so no copy or view of it is made before. Its initial data, and the whole buffer at the
//! close of each write lock on it ([`unlocking`]), go up from title memory to the copy ahead of the next submission
//! (`crate::objfeed::owned_up`). Its release ([`released`]) gives the range back and lets the copy go.
//!
//! Not here, and listed in `docs/event-memory-gaps.md`: the readback objects (they stay mirrored), the final ranges
//! of the heap (`crate::finals`), the object that the layer's registration of the API's resource would make inside
//! the creation.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What the title's creation of a buffer under way on this thread says ([`creating`]), and what was taken inside it.
#[derive(Clone, Copy)]
struct Creating {
    bind: u16,
    mem_flags: u16,
    /// The creation allocates the memory (from the heap for cpu_kind 0/1).
    allocates: bool,
    initial_data: bool,
    /// Inside the title's ring fill: a ring member.
    ring: bool,
    /// Inside the creation of rings whose members are taken ([`taken_rings_making`]).
    taken_ring: bool,
    /// Inside the creation of rings whose members are buffer objects ([`object_rings_making`]).
    object_ring: bool,
    /// The resource the layer registered inside it: (start, bytes), and whether it was taken.
    registered: Option<(usize, usize, bool)>,
    /// Taken as a readback object (`crate::copyback::readbacks`).
    readback: bool,
    /// The class's rule for it, once its memory is known (the heap, or why it is left out).
    decided: Option<Result<crate::event_bufobj::Heap, crate::event_bufobj::Out>>,
}

thread_local! {
    static CREATING: Cell<Option<Creating>> = const { Cell::new(None) };
    /// The title's ring fill calls open on this thread.
    static RING_DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Calls open on this thread of the functions that make the rings whose members are taken.
    static TAKEN_RING_DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Calls open on this thread of the functions that make the rings whose members are buffer objects.
    static OBJECT_RING_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// The title's ring fill begins (`entering`) or ends on this thread: the buffers made between are ring members.
pub fn ring_filling(entering: bool) {
    RING_DEPTH.with(|d| d.set(if entering { d.get() + 1 } else { d.get().saturating_sub(1) }));
}

/// Diagnostics: the creation under way on this thread, as [`creating`] read it: bind flags, mem_flags, a ring member.
#[cfg(feature = "diagnostics")]
pub(crate) fn creation_under_way() -> Option<(u16, u16, bool)> {
    CREATING.with(Cell::get).map(|c| (c.bind, c.mem_flags, c.ring))
}

/// A function that makes rings whose members are taken (the shallow-water rings, the ray-tracing instance rings and
/// two rings of the unordered-access ring creator) begins (`entering`) or ends on this thread: the ring members with a
/// GPU-write bind made between are taken as the GPU's.
pub fn taken_rings_making(entering: bool) {
    TAKEN_RING_DEPTH.with(|d| d.set(if entering { d.get() + 1 } else { d.get().saturating_sub(1) }));
}

/// A function that makes rings whose members are buffer objects of `crate::event_bufobj`'s class despite their
/// copy-destination bind (the ring of 64-byte records) begins (`entering`) or ends on this thread: the ring members
/// made between are in the class if its other rules hold. The title's code gives no member of such a ring to a copy
/// or an unordered view; were one to write it, the object leaves the class as any other does
/// (`crate::event_bufobj::Leave`).
pub fn object_rings_making(entering: bool) {
    OBJECT_RING_DEPTH.with(|d| d.set(if entering { d.get() + 1 } else { d.get().saturating_sub(1) }));
}

/// The bind the class's rule (`crate::event_bufobj::decide`) is asked with for the creation `c`: a member of a ring made
/// inside [`object_rings_making`]'s functions is asked without its copy-destination bit (0x100), which no GPU
/// write of the title's uses on it.
fn class_bind(c: &Creating) -> u16 {
    if c.object_ring && c.bind & 0x80 == 0 { c.bind & !0x100 } else { c.bind }
}

/// The title's creation of a buffer is about to run with these bind flags and mem_flags; `allocates`: its init has
/// no memory, so it allocates; `initial_data`: it copies initial data in. (The class takes both from the memory it
/// finds at the return: they are told for the entries that keep the buffers apart.)
pub fn creating(bind: u16, mem_flags: u16, allocates: bool, initial_data: bool) {
    let ring = RING_DEPTH.with(Cell::get) > 0;
    let taken_ring = ring && TAKEN_RING_DEPTH.with(Cell::get) > 0;
    let object_ring = ring && OBJECT_RING_DEPTH.with(Cell::get) > 0;
    CREATING.with(|c| {
        c.set(Some(Creating { bind, mem_flags, allocates, initial_data, ring, taken_ring, object_ring, registered: None, readback: false, decided: None }))
    });
}

/// The bind flags the take is for: unordered access, or a copy destination.
fn take_bind(bind: u16) -> bool {
    bind & 0x80 != 0 || bind == 0x104 || bind == 0x108
}

/// Why a candidate of the creation under way is not taken.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Left {
    /// A ring member of a ring whose members are not taken.
    Ring,
    /// A readback ring (not ported: its buffers stay mirrored).
    Readback,
    /// Its range is the GPU's in part already.
    Overlap,
}

/// Buffers taken, by (a GPU-write bind or not) x (initial data or not), their bytes, ring members among them, and
/// the candidates left out by [`Left`], with takes given back for a failed creation.
static COUNTS: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];
const TAKEN: usize = 0;
const TAKEN_BYTES: usize = 4;
const TAKEN_RING: usize = 8;
const LEFT: usize = 10;
const FAILED: usize = 13;

/// An entry the layer's table held over a taken buffer's range was taken out (counted: another title buffer still
/// registered over memory the creation was given).
pub(crate) fn stale_entry(_with_copy: bool) {
    STALE_ENTRIES.fetch_add(1, Relaxed);
}

static STALE_ENTRIES: AtomicU64 = AtomicU64::new(0);

/// The layer registers a buffer resource over `[start, start + len)` (`crate::shadow::register`): if it is the buffer
/// the title is creating on this thread and the take's rule holds, the range is the GPU's from now on (taken, with
/// whether it has initial data).
pub(crate) fn registering(start: usize, len: usize) -> crate::shadow::Registered {
    use crate::shadow::Registered;
    if !crate::event_memory::on() {
        return Registered::Mirrored;
    }
    take_rule(start, len)
}

/// [`registering`]'s rule, with the switch taken as on.
fn take_rule(start: usize, len: usize) -> crate::shadow::Registered {
    use crate::shadow::Registered;
    let Some(mut c) = CREATING.with(Cell::get) else { return Registered::Mirrored };
    if c.registered.is_some() {
        return Registered::Mirrored;
    }
    // A readback object (`crate::copyback::readbacks`), in either heap: the readback mark and a GPU-write bind, memory
    // the creation allocated. The GPU's from now on; title memory gets what the lists declare written, copied back
    // behind their submissions. Its title bytes go up once when its copy is made.
    if c.allocates && c.bind & 0x80 != 0 && (c.mem_flags >> 3) & 2 != 0 && c.mem_flags & 0x1F80 != 0x980 && len > 0 {
        let coherent = crate::regions::in_coherent(start, len);
        if (coherent || crate::regions::in_wc_heap(start, len)) && crate::regions::take(start, len) {
            c.registered = Some((start, len, true));
            c.readback = true;
            c.decided = Some(Err(crate::event_bufobj::Out::ReadbackObject));
            CREATING.with(|cell| cell.set(Some(c)));
            crate::copyback::readbacks::created(start, len, coherent);
            return Registered::Taken(true);
        }
    }
    let candidate = c.allocates
        && take_bind(class_bind(&c))
        && c.mem_flags & 3 <= 1
        && c.mem_flags & 0x1F80 != 0x980
        && crate::regions::in_wc_heap(start, len);
    let left = if !candidate {
        None
    } else if c.ring && !c.taken_ring {
        Some(Left::Ring)
    } else if (c.mem_flags >> 3) & 2 != 0 {
        Some(Left::Readback)
    } else if !crate::regions::take(start, len) {
        Some(Left::Overlap)
    } else {
        None
    };
    let taken = candidate && left.is_none();
    c.registered = Some((start, len, taken));
    if taken {
        // A taken buffer is left out of the objects' class for its GPU-write bind.
        c.decided = Some(Err(crate::event_bufobj::Out::GpuWrite));
    }
    CREATING.with(|cell| cell.set(Some(c)));
    if let Some(why) = left {
        COUNTS[LEFT + why as usize].fetch_add(1, Relaxed);
    }
    if taken { Registered::Taken(c.initial_data) } else { Registered::Mirrored }
}

/// At the return of a creation that allocated `resource`'s memory: the take this creation made, if any
/// ([`registering`]), returned. Takes exist only in the write-combined heap, and the title allocates a buffer's memory
/// only from memory no live buffer holds; so another take still standing over memory just allocated is one whose
/// release was not seen: the title has handed its memory out again, and it is given back (counted; must not happen).
/// A creation that did not allocate may lie over a take rightly (its memory is the caller's), and is left alone.
fn stale_takes(resource: &Resource) -> Option<usize> {
    let mine = CREATING.with(Cell::get).and_then(|c| c.registered).filter(|r| r.2).map(|r| r.0);
    if resource.memory == 0 || resource.len == 0 || resource.mem_flags & 4 == 0 {
        return mine;
    }
    for start in crate::regions::taken_meeting(resource.memory, resource.len) {
        if Some(start) == mine {
            continue;
        }
        // A readback object's entry goes with its take, as at its release.
        crate::copyback::readbacks::released(start);
        crate::regions::untake(start);
        crate::shadow::let_go_taken(start as u64);
        if STALE_TAKES.fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                taken = format_args!("{start:#x}"),
                memory = format_args!("{:#x}", resource.memory),
                len = resource.len,
                bind = format_args!("{:#x}", resource.bind),
                "a buffer was created over a buffer the GPU owns whose release was not seen: the old one is given back (said once; counted)"
            );
        }
    }
    mine
}

/// Takes of another buffer found standing over memory just allocated since the start (must be 0).
static STALE_TAKES: AtomicU64 = AtomicU64::new(0);
/// Read locks on taken buffers since the start (must be 0).
static READ_LOCKS_TAKEN: AtomicU64 = AtomicU64::new(0);

/// Whether `resource` is a taken buffer (its range is the GPU's).
fn is_taken(resource: &Resource) -> bool {
    resource.len > 0 && crate::regions::touches_taken(resource.memory, resource.len) && crate::regions::in_taken(resource.memory, resource.len)
}

/// The frame line of the taken buffers (`LEONIDA_EVENT_MEMORY`): taken since the last line and alive.
pub(crate) fn line(frames: f64) {
    static SHOWN: [AtomicU64; 14] = [const { AtomicU64::new(0) }; 14];
    let total: u64 = COUNTS.iter().map(|c| c.load(Relaxed)).sum();
    if !crate::event_memory::on() || total == 0 || frames <= 0.0 {
        return;
    }
    let mut now = [0u64; 14];
    for (i, n) in now.iter_mut().enumerate() {
        let ever = COUNTS[i].load(Relaxed);
        *n = ever - SHOWN[i].swap(ever, Relaxed);
    }
    let [alive, bytes] = crate::regions::taken_now();
    let ups = crate::objfeed::owned_ups();
    tracing::info!(
        "taken buffers (LEONIDA_EVENT_MEMORY), per frame: {:.2} taken ({:.2} ring members, {:.0} KB), {:.2} left out ({} ring, \
         {} readback, {} overlap), {:.2} given back for a failed creation; {alive} alive, {:.1} MB; {} uploads ({:.1} MB, {} \
         without upload memory), {} stale entries, {} stale takes, {} read locks; title copies over memory the GPU owns: \
         {} not done (no host copy), {} partly over a taken buffer (in title memory); {}, {} filled from title memory; \
         {} read backs into it not made, {} copies from it into textures not made",
        now[TAKEN..TAKEN + 4].iter().sum::<u64>() as f64 / frames,
        now[TAKEN_RING] as f64 / frames,
        now[TAKEN_BYTES..TAKEN_BYTES + 4].iter().sum::<u64>() as f64 / frames / 1e3,
        now[LEFT..LEFT + 3].iter().sum::<u64>() as f64 / frames,
        now[LEFT],
        now[LEFT + 1],
        now[LEFT + 2],
        now[FAILED] as f64 / frames,
        bytes as f64 / 1e6,
        ups[0],
        ups[1] as f64 / 1e6,
        ups[2],
        STALE_ENTRIES.load(Relaxed),
        STALE_TAKES.load(Relaxed),
        READ_LOCKS_TAKEN.load(Relaxed),
        crate::regions::refused_count(crate::regions::Refused::Copy),
        crate::regions::refused_count(crate::regions::Refused::CopyPart),
        crate::host::card_constants::owned_words(frames),
        crate::regions::refused_count(crate::regions::Refused::Constants),
        crate::regions::refused_count(crate::regions::Refused::ReadBack),
        crate::regions::refused_count(crate::regions::Refused::Source),
    );
}

/// The title's creation returned (`ok`: it succeeded) on this thread: what the class's rule left a candidate out
/// for is counted.
pub fn create_ended(ok: bool) {
    let Some(c) = CREATING.with(Cell::take) else { return };
    if ok && let Some(Err(why)) = c.decided {
        crate::event_bufobj::left_out(why);
    }
    // A take inside a creation that failed is given back.
    if let Some((start, len, true)) = c.registered {
        if c.readback {
            // Counted as readback objects, not as taken buffers.
            if !ok {
                crate::copyback::readbacks::released(start);
                crate::regions::untake(start);
                crate::shadow::let_go_taken(start as u64);
            }
            let _ = len;
        } else if ok {
            let class = usize::from(c.bind & 0x80 == 0) * 2 + usize::from(c.initial_data);
            COUNTS[TAKEN + class].fetch_add(1, Relaxed);
            COUNTS[TAKEN_BYTES + class].fetch_add(len as u64, Relaxed);
            if c.ring {
                COUNTS[TAKEN_RING].fetch_add(1, Relaxed);
                COUNTS[TAKEN_RING + 1].fetch_add(len as u64, Relaxed);
            }
        } else {
            crate::regions::untake(start);
            crate::shadow::let_go_taken(start as u64);
            COUNTS[FAILED].fetch_add(1, Relaxed);
        }
    }
}

/// A buffer resource as the title's init and resource record give it (the memory field at its offset, the count and
/// stride that give `len`, the bind flags and mem_flags).
#[derive(Clone, Copy, Debug)]
pub struct Resource {
    pub mem_flags: u16,
    /// The bind flags (0x80: unordered access, written by shaders).
    pub bind: u16,
    pub memory: usize,
    /// count * stride: the buffer's bytes.
    pub len: usize,
}

impl Resource {
    /// `mem_flags & 0x1F80` (format << 7) is 0x980 for textures; the lock and the unlock dispatch on it.
    fn texture(&self) -> bool {
        self.mem_flags & 0x1F80 == 0x980
    }
}

/// A title lock (pointer, size, resource, mode) as it is at a call.
#[derive(Clone, Copy, Debug)]
pub struct Lock {
    pub ptr: usize,
    pub size: usize,
    /// 1 read, 2 write, 3 read-write, 4 discard, 5 no-overwrite.
    pub mode: u8,
    /// `None` for a null resource.
    pub resource: Option<Resource>,
}

/// A write lock seen open, by its pointer.
struct Open {
    end: usize,
    /// Locks opened on the range and not yet unlocked.
    openers: u32,
}

static OPEN: Mutex<BTreeMap<usize, Open>> = Mutex::new(BTreeMap::new());

fn open() -> std::sync::MutexGuard<'static, BTreeMap<usize, Open>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the title has a write lock open at `at` in the write-combined
/// heap (`crate::writers` names the byte at a fault). Only the diagnostics
/// writers report asks.
#[cfg(feature = "diagnostics")]
pub(crate) fn lock_open_at(at: usize) -> bool {
    let open = open();
    open.range(..=at).next_back().is_some_and(|(_, o)| at < o.end)
}

/// The title's creation returned true for `resource`, having allocated its memory: the object of
/// `crate::event_bufobj`'s class, if the rule holds, goes into the registry, and objects still registered over its memory
/// whose release was not seen are let go.
pub fn created(resource: Resource, _initial_data: bool) {
    if !crate::event_memory::on() || resource.memory == 0 || resource.len == 0 {
        return;
    }
    let _taken_here = stale_takes(&resource);
    let Some(mut c) = CREATING.with(Cell::get) else { return };
    // A buffer the layer took inside the creation (a taken buffer, a readback object) keeps what its take decided:
    // no object of the class.
    let object = if resource.texture() || c.registered.is_some_and(|r| r.2) {
        None
    } else {
        let decided = crate::event_bufobj::decide(class_bind(&c), c.mem_flags, resource.memory, resource.len);
        c.decided = Some(decided);
        CREATING.with(|cell| cell.set(Some(c)));
        decided.ok().map(|heap| crate::event_bufobj::Object::new(resource.memory, resource.len, c.bind, c.mem_flags, heap, false))
    };
    // Diagnostics: the creation, with what became of it.
    #[cfg(feature = "diagnostics")]
    if crate::regions::in_wc_heap(resource.memory, 0) || crate::regions::in_coherent(resource.memory, 0) {
        use crate::event_bufobj::seen::Verdict;
        let verdict = match c.decided {
            Some(Ok(heap)) => Verdict::Registered(heap),
            Some(Err(why)) => Verdict::Out(why),
            None if resource.texture() => Verdict::Texture,
            None => Verdict::Undecided,
        };
        crate::event_bufobj::seen::seen(resource.memory, resource.len, false, verdict, object.as_deref());
    }
    let stale = match &object {
        Some(object) => crate::event_bufobj::created(object),
        None => crate::event_bufobj::allocated_over(resource.memory, resource.len),
    };
    for gone in stale {
        crate::objfeed::let_go(&gone);
    }
}

/// The title's creation returned true for `resource` without allocating: its memory is the caller's. With the
/// memory starting in one of the two heaps, it is a candidate by the same rule as one that allocated, and one
/// more: no registered buffer or object holds a byte of it (an alias over a live owner, whose events say when the
/// bytes change; nothing is let go). In the class it is registered at the return, and its release is seen at the
/// buffer's own release ([`buffer_releasing`]).
pub fn created_borrowed(resource: Resource) {
    use crate::event_bufobj::Out;
    if !crate::event_memory::on()
        || !BORROWED_RELEASES.load(std::sync::atomic::Ordering::Relaxed)
        || resource.memory == 0
        || resource.len == 0
        || resource.texture()
    {
        return;
    }
    let (start, len) = (resource.memory, resource.len);
    if !crate::regions::in_wc_heap(start, 0) && !crate::regions::in_coherent(start, 0) {
        return;
    }
    let Some(c) = CREATING.with(Cell::get) else { return };
    let decided = if c.registered.is_some() {
        Err(Out::Api)
    } else {
        crate::event_bufobj::decide(class_bind(&c), c.mem_flags, start, len).and_then(|heap| {
            if crate::shadow::meets_registered(start, len) || crate::event_bufobj::meets(start, len) { Err(Out::Over) } else { Ok(heap) }
        })
    };
    let object = decided.ok().map(|heap| crate::event_bufobj::Object::new(start, len, c.bind, c.mem_flags, heap, true));
    let decided = match &object {
        Some(object) if crate::event_bufobj::created_borrowed(object) => decided,
        Some(_) => Err(Out::Over),
        None => decided,
    };
    if let Err(why) = decided {
        crate::event_bufobj::borrowed_out(why);
    }
    #[cfg(feature = "diagnostics")]
    {
        use crate::event_bufobj::seen::Verdict;
        let verdict = match decided {
            Ok(heap) => Verdict::Registered(heap),
            Err(why) => Verdict::Out(why),
        };
        crate::event_bufobj::seen::seen(start, len, true, verdict, object.as_deref().filter(|_| decided.is_ok()));
    }
}

/// Where the title keeps what the ring functions read of the calling thread, and nothing else: read by the open-lock
/// diagnostic of the two rings locked across the render frame (`crate::event_bufobj::rings`, diagnostics).
#[derive(Clone, Copy, Debug)]
pub struct RingWatch {
    /// The slot of the thread's TLS array holding the title's static TLS block (`leonida_loader::title_tls_index`).
    pub tls_index: Option<u32>,
    /// The thread's flags byte in that block (+0x12D8) and the bits the ring functions test (6: the snapshot count,
    /// else the live one).
    pub flags_at: usize,
    pub flags_mask: u8,
    /// The live game tick count (a dword), and the pointer to the snapshot count, as addresses.
    pub live_counter: usize,
    pub snapshot_counter: usize,
}

/// The open-lock diagnostic's thread state is read as `watch` says (once, before the title runs).
pub fn watch_rings(watch: RingWatch) {
    #[cfg(feature = "diagnostics")]
    crate::event_bufobj::rings::watch(watch);
    #[cfg(not(feature = "diagnostics"))]
    let _ = watch;
}

/// The title's ring lock returned true on one of the two watched rings (its global at image offset `name`, the ring
/// object `ring`): `member` the index of the member locked, if it is one of the `count` members whose memory is
/// `members`, and the ring's counter (ring+0x20) after the lock. Diagnostics.
pub fn watched_ring_locked(name: usize, ring: usize, member: Option<u8>, members: [usize; 3], count: u8, counter: u64) {
    #[cfg(feature = "diagnostics")]
    crate::event_bufobj::rings::opened(name, ring, member, members, count, counter);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (name, ring, member, members, count, counter);
}

/// Whether the releases of buffers on borrowed memory are seen ([`buffer_releasing`]): without them none is
/// registered.
static BORROWED_RELEASES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The hook that tells [`buffer_releasing`] is placed.
pub fn borrowed_releases_seen() {
    BORROWED_RELEASES.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The title's buffer release is about to run for `resource`: if its memory is borrowed (the creation did not
/// allocate it, so the memory's release is not told), the object of `crate::event_bufobj` on it, if any, goes.
pub fn buffer_releasing(resource: Resource) {
    if resource.memory == 0 || resource.mem_flags & 4 != 0 {
        return;
    }
    if let Some(object) = crate::event_bufobj::released_borrowed(resource.memory) {
        crate::objfeed::let_go(&object);
    }
    #[cfg(feature = "diagnostics")]
    crate::event_bufobj::seen::gone(resource.memory, true);
}

/// The buffer memory at `memory` (cpu_kind `cpu_kind`) is about to go back to its heap: the object of
/// `crate::event_bufobj` there (either heap, in the class or not) goes, however it was registered.
pub fn released(memory: usize, cpu_kind: u8) {
    if memory == 0 || !crate::event_memory::on() {
        return;
    }
    if let Some(object) = crate::event_bufobj::released(memory) {
        crate::objfeed::let_go(&object);
    }
    #[cfg(feature = "diagnostics")]
    crate::event_bufobj::seen::gone(memory, false);
    // A readback object (either heap): no longer the GPU's.
    if crate::copyback::readbacks::released(memory) {
        crate::regions::untake(memory);
        crate::shadow::let_go_taken(memory as u64);
        return;
    }
    // A buffer the GPU owns, in the write-combined heap: no longer the GPU's.
    if cpu_kind <= 1 && crate::regions::untake(memory) {
        crate::shadow::let_go_taken(memory as u64);
    }
}

/// The buffer object of the class that `lock` is on: the object at the lock's resource's memory, else the one
/// holding its pointer.
fn lock_object(lock: &Lock) -> Option<std::sync::Arc<crate::event_bufobj::Object>> {
    let object = lock.resource.and_then(|resource| crate::event_bufobj::at(resource.memory)).or_else(|| crate::event_bufobj::holding(lock.ptr))?;
    object.in_class().then_some(object)
}

/// The title's lock returned true for `lock`: on a buffer object, a read lock takes it out of the class (the CPU
/// reads GPU output there) and any other lock is noted open on it; any other lock that may write over the heap is
/// noted open ([`unlocking`] counts its openers).
pub fn locked(lock: Lock) {
    if lock.ptr == 0 || lock.size == 0 || !crate::event_memory::on() {
        return;
    }
    // A readback object: a read lock finds the newest copy landed, counted by what that is
    // (`crate::copyback::readbacks`).
    if let Some(rb) = lock.resource.and_then(|r| crate::copyback::readbacks::at(r.memory)) {
        crate::copyback::readbacks::locked(&rb, lock.mode == 1);
        return;
    }
    if let Some(object) = lock_object(&lock) {
        if lock.mode == 1 {
            object.leave(crate::event_bufobj::Leave::ReadLock);
        } else {
            crate::event_bufobj::lock_opened(&object);
        }
        return;
    }
    // A read lock on a buffer the GPU owns: the title reads GPU output there, which title memory does not hold
    // (must be 0).
    if lock.mode == 1 {
        if let Some(resource) = lock.resource
            && is_taken(&resource)
            && READ_LOCKS_TAKEN.fetch_add(1, Relaxed) == 0
        {
            tracing::warn!(
                memory = format_args!("{:#x}", resource.memory),
                len = resource.len,
                bind = format_args!("{:#x}", resource.bind),
                "a read lock on a buffer the GPU owns: the title reads GPU output that title memory does not hold (said once; counted)"
            );
        }
        return;
    }
    let Some(end) = lock.ptr.checked_add(lock.size) else { return };
    if !crate::regions::meets_wc_heap(lock.ptr, lock.size) {
        return;
    }
    let mut open = open();
    let entry = open.entry(lock.ptr).or_insert(Open { end, openers: 0 });
    entry.end = entry.end.max(end);
    entry.openers += 1;
}

/// The title's unlock is about to run for `lock`, the end of a write window: on a buffer object the whole object
/// goes up from title memory, whether the lock's opening was seen or not; before its first use nothing does. On a
/// taken buffer the whole buffer goes up only when the close matches a lock seen open ([`locked`] counts its
/// openers).
pub fn unlocking(lock: Lock) {
    if lock.ptr == 0 || lock.size == 0 || !crate::event_memory::on() {
        return;
    }
    // A readback object: a CPU write found at the close goes up whole.
    if let Some(rb) = lock.resource.and_then(|r| crate::copyback::readbacks::at(r.memory)) {
        crate::copyback::readbacks::closing(&rb);
        return;
    }
    if lock.mode != 1
        && let Some(object) = lock_object(&lock)
    {
        crate::event_bufobj::lock_closing(&object);
        let (how, bytes) = crate::objfeed::written(&object);
        crate::event_bufobj::closed(how, bytes);
        return;
    }
    let Some(resource) = lock.resource else { return };
    if !crate::regions::meets_wc_heap(lock.ptr, lock.size) {
        return;
    }
    let seen = {
        let mut open = open();
        match open.get_mut(&lock.ptr) {
            None => None,
            Some(entry) => {
                entry.openers -= 1;
                let last = entry.openers == 0;
                if last {
                    open.remove(&lock.ptr);
                }
                Some(last)
            }
        }
    };
    // A taken buffer: the whole buffer goes up from title memory to its copy ahead of the next submission, when the
    // close matches a lock seen open.
    if seen.is_some() && lock.mode != 1 && is_taken(&resource) {
        crate::shadow::taken_written(resource.memory as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_bind_drops_the_copy_destination_bit_inside_an_object_ring() {
        let mut c = Creating {
            bind: 0x108,
            mem_flags: 4,
            allocates: true,
            initial_data: false,
            ring: true,
            taken_ring: false,
            object_ring: true,
            registered: None,
            readback: false,
            decided: None,
        };
        assert_eq!(class_bind(&c), 0x8);
        c.bind = 0x88;
        assert_eq!(class_bind(&c), 0x88);
        c.object_ring = false;
        c.bind = 0x108;
        assert_eq!(class_bind(&c), 0x108);
    }

    /// A creation of a buffer with `bind` and `mem_flags` that allocates, on this thread, with the title's ring fill
    /// and the taken rings' functions open as asked.
    fn creation(bind: u16, mem_flags: u16, ring: bool, taken_ring: bool, initial_data: bool) {
        if ring {
            ring_filling(true);
        }
        if taken_ring {
            taken_rings_making(true);
        }
        creating(bind, mem_flags, true, initial_data);
        if taken_ring {
            taken_rings_making(false);
        }
        if ring {
            ring_filling(false);
        }
    }

    #[test]
    fn a_buffer_with_a_gpu_write_bind_is_taken_at_its_registration_and_given_back_when_its_creation_fails() {
        use crate::shadow::Registered;
        // Addresses no other test uses.
        let heap = 0x7400_0000_0000usize;
        crate::regions::test_wc_heap(heap, 0x100_0000);
        // Unordered access, no ring: taken, with its initial data told.
        creation(0x80, 4, false, false, true);
        assert!(matches!(take_rule(heap, 0x1000), Registered::Taken(true)));
        assert!(crate::regions::in_taken(heap, 0x1000));
        // A second registration inside the same creation is not the buffer's.
        assert!(matches!(take_rule(heap + 0x1000, 0x1000), Registered::Mirrored));
        create_ended(false);
        assert!(!crate::regions::in_taken(heap, 1), "a failed creation gives its take back");
        // A copy destination in a ring made inside a taken rings' function: taken, no initial data.
        creation(0x108, 4, true, true, false);
        assert!(matches!(take_rule(heap + 0x2000, 0x1000), Registered::Taken(false)));
        create_ended(true);
        assert!(crate::regions::in_taken(heap + 0x2000, 0x1000));
        assert!(crate::regions::untake(heap + 0x2000));
    }

    #[test]
    fn a_readback_object_is_taken_as_such_and_given_back_at_its_release() {
        use crate::shadow::Registered;
        let heap = 0x7480_0000_0000usize;
        crate::regions::test_wc_heap(heap, 0x100_0000);
        // The readback mark and a GPU-write bind, in the write-combined heap: taken, as a readback object.
        creation(0x80, 4 | (2 << 3), false, false, false);
        assert!(matches!(take_rule(heap, 0x1000), Registered::Taken(true)));
        create_ended(true);
        assert!(crate::regions::in_taken(heap, 0x1000));
        assert!(crate::copyback::readbacks::at(heap).is_some());
        // Its release gives the object and the take back (`released` itself acts only with the switch on).
        assert!(crate::copyback::readbacks::released(heap));
        assert!(crate::regions::untake(heap));
        assert!(crate::copyback::readbacks::at(heap).is_none());
    }

    #[test]
    fn what_the_take_rule_leaves_out_stays_mirrored() {
        use crate::shadow::Registered;
        let heap = 0x7500_0000_0000usize;
        crate::regions::test_wc_heap(heap, 0x100_0000);
        // A shader-read buffer, not a GPU-write bind.
        creation(0x8, 4, false, false, false);
        assert!(matches!(take_rule(heap, 0x1000), Registered::Mirrored));
        create_ended(true);
        // A ring member of a ring whose members are not taken.
        creation(0x80, 4, true, false, false);
        assert!(matches!(take_rule(heap + 0x1000, 0x1000), Registered::Mirrored));
        create_ended(true);
        // A readback ring (bit 2 of the GPU's kind) that is not a readback object (no GPU-write bind): mirrored.
        creation(0x8, 4 | (2 << 3), false, false, false);
        assert!(matches!(take_rule(heap + 0x2000, 0x1000), Registered::Mirrored));
        create_ended(true);
        // A texture's format bits.
        creation(0x80, 4 | 0x980, false, false, false);
        assert!(matches!(take_rule(heap + 0x3000, 0x1000), Registered::Mirrored));
        create_ended(true);
        // Memory outside the heap.
        creation(0x80, 4, false, false, false);
        assert!(matches!(take_rule(0x7600_0000_0000, 0x1000), Registered::Mirrored));
        create_ended(true);
        // Overlapping a taken range: left out, and the first stays taken.
        creation(0x80, 4, false, false, false);
        assert!(matches!(take_rule(heap + 0x8000, 0x1000), Registered::Taken(false)));
        create_ended(true);
        creation(0x80, 4, false, false, false);
        assert!(matches!(take_rule(heap + 0x8800, 0x1000), Registered::Mirrored));
        create_ended(true);
        assert!(crate::regions::untake(heap + 0x8000));
        assert!(!crate::regions::in_taken(heap, 0x20000));
    }

    #[test]
    fn a_creation_over_a_take_whose_release_was_not_seen_gives_it_back() {
        let heap = 0x7700_0000_0000usize;
        crate::regions::test_wc_heap(heap, 0x100_0000);
        assert!(crate::regions::take(heap, 0x2000));
        // The title allocated the same memory again: the old take goes.
        creation(0x8, 4, false, false, false);
        let resource = Resource { mem_flags: 4, bind: 0x8, memory: heap + 0x1000, len: 0x1000 };
        assert_eq!(stale_takes(&resource), None);
        assert!(!crate::regions::in_taken(heap, 1));
        create_ended(true);
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_creation_under_way_is_told_with_its_flags_and_whether_it_is_a_ring_member() {
        ring_filling(true);
        creating(0x88, 5, true, false);
        assert_eq!(creation_under_way(), Some((0x88, 5, true)));
        ring_filling(false);
        create_ended(true);
        assert_eq!(creation_under_way(), None);
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_creation_in_the_two_heaps_is_seen_with_what_became_of_it_until_its_release() {
        use crate::event_bufobj::seen::{Verdict, holding};
        use crate::event_bufobj::{Heap, Out};
        use crate::shadow::Registered;
        // Addresses no other test uses.
        let heap = 0x6600_0000_0000usize;
        crate::regions::test_wc_heap(heap, 0x100_0000);
        crate::event_memory::ON_IN_TEST.set(true);
        let resource = |at: usize, bind: u16, mem_flags: u16| Resource { mem_flags, bind, memory: at, len: 0x1000 };
        // An object of the class.
        creating(0x8, 4, true, false);
        created(resource(heap, 0x8, 4), false);
        create_ended(true);
        let d = holding(heap).expect("the creation is seen");
        assert_eq!((d.verdict, d.borrowed, d.flags), (Verdict::Registered(Heap::WcHeap), false, Some((0x8, 4, false))));
        assert!(crate::event_bufobj::at(heap).is_some());
        // A taken buffer: left out for its GPU-write bind.
        creating(0x80, 4, true, false);
        assert!(matches!(take_rule(heap + 0x2000, 0x1000), Registered::Taken(false)));
        created(resource(heap + 0x2000, 0x80, 4), false);
        create_ended(true);
        assert_eq!(holding(heap + 0x2000).map(|d| d.verdict), Some(Verdict::Out(Out::GpuWrite)));
        assert!(crate::event_bufobj::at(heap + 0x2000).is_none(), "no object for a taken buffer");
        // A readback object: left out as such, not for its bind.
        creating(0x80, 4 | (2 << 3), true, false);
        assert!(matches!(take_rule(heap + 0x4000, 0x1000), Registered::Taken(true)));
        created(resource(heap + 0x4000, 0x80, 4 | (2 << 3)), false);
        create_ended(true);
        assert_eq!(holding(heap + 0x4000).map(|d| d.verdict), Some(Verdict::Out(Out::ReadbackObject)));
        assert!(crate::event_bufobj::at(heap + 0x4000).is_none(), "no object for a readback object");
        // A texture.
        creating(0x8, 4 | 0x980, true, false);
        created(resource(heap + 0x6000, 0x8, 4 | 0x980), false);
        create_ended(true);
        assert_eq!(holding(heap + 0x6000).map(|d| d.verdict), Some(Verdict::Texture));
        // The releases of their memory: the records go.
        for at in [heap, heap + 0x2000, heap + 0x4000, heap + 0x6000] {
            released(at, 0);
            assert!(holding(at).is_none(), "{at:#x}");
        }
        assert!(crate::event_bufobj::at(heap).is_none());
        crate::event_memory::ON_IN_TEST.set(false);
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_creation_on_borrowed_memory_is_seen_and_goes_at_the_buffers_release() {
        use crate::event_bufobj::seen::{Verdict, holding};
        use crate::event_bufobj::{Heap, Out};
        use crate::shadow::Registered;
        // Addresses no other test uses.
        let heap = 0x6700_0000_0000usize;
        crate::regions::test_wc_heap(heap, 0x100_0000);
        crate::event_memory::ON_IN_TEST.set(true);
        borrowed_releases_seen();
        let resource = |at: usize| Resource { mem_flags: 0, bind: 0x8, memory: at, len: 0x100 };
        creating(0x8, 0, false, false);
        created_borrowed(resource(heap));
        create_ended(true);
        assert_eq!(holding(heap).map(|d| (d.verdict, d.borrowed)), Some((Verdict::Registered(Heap::WcHeap), true)));
        assert!(crate::event_bufobj::at(heap).is_some());
        // The API made a resource for it inside the creation: left out, as such.
        creating(0x8, 0, false, false);
        assert!(matches!(take_rule(heap + 0x1000, 0x100), Registered::Mirrored));
        created_borrowed(resource(heap + 0x1000));
        create_ended(true);
        assert_eq!(holding(heap + 0x1000).map(|d| (d.verdict, d.borrowed)), Some((Verdict::Out(Out::Api), true)));
        assert!(crate::event_bufobj::at(heap + 0x1000).is_none(), "not registered");
        // The buffers' releases: their records go, and the object.
        for at in [heap, heap + 0x1000] {
            buffer_releasing(resource(at));
            assert!(holding(at).is_none(), "{at:#x}");
        }
        assert!(crate::event_bufobj::at(heap).is_none());
        crate::event_memory::ON_IN_TEST.set(false);
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_watched_rings_lock_goes_to_the_open_lock_watch() {
        // A name no other test uses; the ring object is read at +0x20 by the first uses said.
        let name = 0x1_0003;
        let ring = Box::new([0u64; 8]);
        watched_ring_locked(name, ring.as_ptr() as usize, Some(0), [0x6800_0000_0000, 0x6800_0001_0000, 0], 2, 0);
        assert_eq!(crate::event_bufobj::rings::opens_of(name), 1);
    }

    #[test]
    fn ring_depths_are_counted_per_thread() {
        ring_filling(true);
        object_rings_making(true);
        creating(0x108, 4, true, false);
        let c = CREATING.with(Cell::get).unwrap();
        assert!(c.object_ring);
        object_rings_making(false);
        ring_filling(false);
        creating(0x8, 4, true, false);
        let c = CREATING.with(Cell::get).unwrap();
        assert!(!c.object_ring);
        create_ended(true);
        assert!(CREATING.with(Cell::get).is_none());
    }
}
