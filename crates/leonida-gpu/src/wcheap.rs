//! The title's write-combined heap: a buffer there is final from the end
//! of a write of the title's to the next one. The mechanism is
//! `crate::finals` (class [`Class::WcHeap`]); this module holds what the
//! title's calls say.
//!
//! **What the title says.** A buffer
//! lies in the heap when its creator's cpu_kind (mem_flags & 3) is 0 or 1
//! and `gbuf_create_resource` (0x14006DC20) allocated its memory
//! (`xmem_alloc_gpu_memory` 0x142474690 -> `xmem_alloc_from_wc_heap`;
//! mem_flags bit 2 says so). Every CPU write to such a buffer the analysis
//! found is inside a window that ends at `tex_unlock` (0x144E8ABE0): a
//! `gbuf_ring_lock_write` (0x145121550) or a `tex_lock` (0x145121690)
//! window, or the initial-data copy inside `gbuf_create_resource`. The
//! unlock carries the whole locked range (the lock's pointer and size, the
//! whole buffer); its written range is never set. A buffer's memory goes
//! back to the heap through `gbuf_release_parts` (0x144FAFE10), which names
//! it.
//!
//! **What is done with it.** The front end detours those functions
//! (`leonida_game::hooks`, per build). A write lock opened over the heap
//! ends what is final there and is noted open ([`locked`]); its unlock
//! ([`unlocking`]) makes the locked part of the buffer final with a new
//! generation, if the lock was seen open, it was a write lock (mode 2)
//! and this was its last opener. A creation with initial data makes the
//! buffer final ([`created`]); one without, and a release ([`released`]),
//! end what is final there. Only
//! ranges in the heap's reservation (`crate::regions::in_wc_heap`) are
//! touched; ranges that never had an event are as before.
//!
//! Diagnostics builds count the events and classify the heap's refreshes
//! in the frame lines ([`report`]); `LEONIDA_WCHEAP_FINAL_CHECK=1` checks
//! that a final range's bytes do not change (`crate::finals`).
//!
//! **Buffers the GPU writes** (with the hooks above). A buffer
//! `gbuf_create_resource` allocates in the heap with the unordered-access
//! bind (0x80) or a copy-destination bind (0x104, 0x108), that is not a
//! readback ring (bit 2 of the GPU's kind, `(mem_flags >> 3) & 2`) and not
//! a ring member (made inside `gbuf_ring_fill` 0x1424959D0, through which
//! every buffer ring makes its members, whatever their bind), is the GPU's
//! from its creation to its release, as the alias pool is
//! (`crate::regions::take`): its host copy is a buffer in the card's memory
//! that nothing refreshes, snapshots, compares or writes back. So are the
//! members with that bind of the rings made inside three functions
//! ([`taken_rings_making`]):
//! the shallow-water simulation's two rings (`sub_145D158A0`), which no CPU
//! code writes or locks after their creation; the ray-tracing scene
//! objects' instance rings (`gbuf_rtobj_create_instance_rings_q`); and the
//! rings of `gbuf_ring_create_rw_uav3_q`, ring 14AB1A5A8+0x10 and the
//! per-view record writer's ring. The CPU writes the last three under the
//! ring lock and unlocks before the work that reads them is recorded,
//! shaders rewrite them in place and later shaders read them, and no CPU
//! code reads them. The members of the rings made inside
//! [`object_rings_making`]'s functions (the rec64 ring,
//! `gbuf_rec64_ring_create`: bind 0x108, written whole by the CPU under the
//! ring lock, only read by the GPU) are buffer objects of `crate::bufobj`'s
//! class, their copy-destination bind notwithstanding. Every other ring
//! member is not taken. A buffer is taken
//! where the layer registers its resource, inside the title's creation
//! ([`creating`] at its entry, [`taking`] from `crate::shadow::register`),
//! so no copy or view of it is made before. Its initial data, and the whole
//! buffer at the close of each write lock on it ([`unlocking`]), go up from
//! title memory to the copy ahead of the next submission
//! (`crate::shadow::owned_sends`). Its release ([`released`]) gives the
//! range back and lets the copy go.
//!
//! The registry of the heap's buffers (bind, initial data, write locks,
//! ring membership, creation chain: [`registry`]) is kept in diagnostics
//! builds (`crate::askwhy` reads it). In diagnostics builds the taken ring
//! members' title bytes are hashed at their creation and at
//! each write lock's close and again each frame where no lock is open
//! ([`check`]): a difference is a CPU write with no event.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

use crate::finals::{Class, Ended};

/// What the title's creation of a buffer under way on this thread says
/// ([`creating`]), and what was taken inside it.
#[derive(Clone, Copy)]
struct Creating {
    bind: u16,
    mem_flags: u16,
    /// The creation allocates the memory (from the heap for cpu_kind 0/1).
    allocates: bool,
    initial_data: bool,
    /// Inside `gbuf_ring_fill`: a ring member.
    ring: bool,
    /// Inside the creation of rings whose members are taken
    /// ([`taken_rings_making`]).
    taken_ring: bool,
    /// Inside the creation of rings whose members are buffer objects
    /// ([`object_rings_making`]).
    object_ring: bool,
    /// The resource the layer registered inside it: (start, bytes), and
    /// whether it was taken.
    registered: Option<(usize, usize, bool)>,
    /// Taken as a readback object (`crate::copyback::readbacks`).
    readback: bool,
    /// The class's rule for it (`crate::bufobj`), once its memory is
    /// known (the heap, or why it is left out).
    decided: Option<Result<crate::bufobj::Heap, crate::bufobj::Out>>,
    /// The bytes `gbuf_create_resource` is allocating ([`allocating`], with
    /// the census on); 0 before. For the census of diagnostics builds.
    #[cfg(any(feature = "diagnostics", test))]
    size: usize,
}

thread_local! {
    static CREATING: Cell<Option<Creating>> = const { Cell::new(None) };
    /// The buffer object of `crate::bufobj` the layer registered inside the
    /// creation under way on this thread.
    static OBJECT: std::cell::RefCell<Option<std::sync::Arc<crate::bufobj::Object>>> =
        const { std::cell::RefCell::new(None) };
    /// `gbuf_ring_fill` calls open on this thread.
    static RING_DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Calls open on this thread of the functions that make the rings whose
    /// members are taken.
    static TAKEN_RING_DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Calls open on this thread of the functions that make the rings whose
    /// members are buffer objects.
    static OBJECT_RING_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// `gbuf_ring_fill` begins (`entering`) or ends on this thread: the buffers
/// made between are ring members.
pub fn ring_filling(entering: bool) {
    RING_DEPTH.with(|d| d.set(if entering { d.get() + 1 } else { d.get().saturating_sub(1) }));
}

/// Diagnostics: the creation under way on this thread, as [`creating`]
/// read it: bind flags, mem_flags, a ring member.
#[cfg(feature = "diagnostics")]
pub(crate) fn creation_under_way() -> Option<(u16, u16, bool)> {
    CREATING.with(Cell::get).map(|c| (c.bind, c.mem_flags, c.ring))
}

/// A function that makes rings whose members are taken (the shallow-water
/// rings, the ray-tracing instance rings, the rings of
/// `gbuf_ring_create_rw_uav3_q`) begins (`entering`) or ends on
/// this thread: the ring members with a GPU-write bind made between are
/// taken as the GPU's.
pub fn taken_rings_making(entering: bool) {
    TAKEN_RING_DEPTH.with(|d| d.set(if entering { d.get() + 1 } else { d.get().saturating_sub(1) }));
}

/// A function that makes rings whose members are buffer objects of
/// `crate::bufobj`'s class despite their copy-destination bind (the rec64
/// ring) begins (`entering`) or ends on this thread: the ring members made
/// between are in the class if its other rules hold. The title's code
/// gives no member of such a ring to a copy or an unordered view; were one
/// to write it, the object leaves the class as any other does
/// (`crate::bufobj::Leave`).
pub fn object_rings_making(entering: bool) {
    OBJECT_RING_DEPTH.with(|d| d.set(if entering { d.get() + 1 } else { d.get().saturating_sub(1) }));
}

/// The bind flags the take is for: unordered access, or a copy destination.
fn take_bind(bind: u16) -> bool {
    bind & 0x80 != 0 || bind == 0x104 || bind == 0x108
}

/// The bind the class's rule (`crate::bufobj::decide`) is asked with for
/// the creation `c`: a member of a ring made inside
/// [`object_rings_making`]'s functions is asked without its
/// copy-destination bit (0x100), which no GPU write of the title's uses on
/// it.
fn class_bind(c: &Creating) -> u16 {
    if c.object_ring && c.bind & 0x80 == 0 { c.bind & !0x100 } else { c.bind }
}

/// What a creation's buffer is to the layer, as far as the creation alone
/// says ([`predicted`]): where its memory lies and whether a range there is
/// taken already are not in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// Mirrored as any title memory.
    Mirrored = 0,
    /// A buffer object of `crate::bufobj`.
    Object,
    /// A taken buffer that is no ring member.
    Taken,
    /// A taken ring member: the CPU writes it under the ring lock.
    TakenRing,
    /// A readback object (`crate::copyback::readbacks`).
    ReadbackObject,
    /// On memory the caller gave: the creation allocates nothing.
    Borrowed,
    /// A texture.
    Texture,
}

/// How many [`Kind`]s there are.
pub const KINDS: usize = Kind::Texture as usize + 1;

/// The readback mark: bit 2 of the GPU's kind.
fn readback_mark(c: &Creating) -> bool {
    (c.mem_flags >> 3) & 2 != 0
}

/// Not a texture (`mem_flags & 0x1F80` is 0x980 for one).
fn buffer(c: &Creating) -> bool {
    c.mem_flags & 0x1F80 != 0x980
}

/// A readback object's creation, but for where its memory lies.
fn readback_object(c: &Creating) -> bool {
    c.allocates && c.bind & 0x80 != 0 && readback_mark(c) && buffer(c)
}

/// A candidate of the take, but for where its memory lies.
fn take_candidate(c: &Creating) -> bool {
    c.allocates && take_bind(class_bind(c)) && c.mem_flags & 3 <= 1 && buffer(c)
}

/// Why a candidate of the take is left, by the creation alone.
fn left_by_creation(c: &Creating) -> Option<Left> {
    if c.ring && !c.taken_ring {
        Some(Left::Ring)
    } else if readback_mark(c) {
        Some(Left::Readback)
    } else {
        None
    }
}

/// What [`registering`] makes of the creation `c` when its memory lies in
/// the heap its kind is allocated from and nothing there is taken already:
/// the same rules, without the addresses.
fn predicted(c: &Creating) -> Kind {
    if !c.allocates {
        return Kind::Borrowed;
    }
    if !buffer(c) {
        return Kind::Texture;
    }
    if readback_object(c) {
        return Kind::ReadbackObject;
    }
    if take_candidate(c) {
        return match left_by_creation(c) {
            Some(_) => Kind::Mirrored,
            None if c.ring => Kind::TakenRing,
            None => Kind::Taken,
        };
    }
    match crate::bufobj::decide_by_creation(class_bind(c), c.mem_flags) {
        Ok(()) => Kind::Object,
        Err(_) => Kind::Mirrored,
    }
}

/// `gbuf_create_resource` is about to allocate `size` bytes for the creation
/// under way on this thread: its predicted kind. `None` with no creation
/// under way. In diagnostics builds with the census on
/// (`LEONIDA_TITLE_REBAR_CENSUS`) the size is noted on the creation for it;
/// otherwise nothing is written.
pub fn allocating(size: usize) -> Option<Kind> {
    let c = CREATING.with(Cell::get)?;
    #[cfg(any(feature = "diagnostics", test))]
    if crate::censuson::on() {
        CREATING.with(|cell| cell.set(Some(Creating { size, ..c })));
    }
    #[cfg(not(any(feature = "diagnostics", test)))]
    let _ = size;
    Some(predicted(&c))
}

/// What was registered for the creation `c`, as a [`Kind`].
#[cfg(any(feature = "diagnostics", test))]
fn made(c: &Creating) -> Kind {
    match c.registered {
        Some((_, _, true)) if c.readback => Kind::ReadbackObject,
        Some((_, _, true)) if c.ring => Kind::TakenRing,
        Some((_, _, true)) => Kind::Taken,
        _ if matches!(c.decided, Some(Ok(_))) => Kind::Object,
        _ if !buffer(c) => Kind::Texture,
        _ => Kind::Mirrored,
    }
}

/// What the census is told of the creation `c` at its end (`ok`: it
/// succeeded): nothing for one that failed or that allocated nothing; else
/// its predicted kind, the kind made, the bytes noted at the allocation and
/// whether a resource was registered inside it.
#[cfg(any(feature = "diagnostics", test))]
fn census_of(ok: bool, c: &Creating) -> Option<(Kind, Kind, usize, bool)> {
    (ok && c.allocates).then(|| (predicted(c), made(c), c.size, c.registered.is_some()))
}

/// `gbuf_create_resource` is about to run for a buffer with these bind
/// flags and mem_flags; `allocates`: its init has no memory, so it
/// allocates; `initial_data`: it copies initial data in.
pub fn creating(bind: u16, mem_flags: u16, allocates: bool, initial_data: bool) {
    let ring = RING_DEPTH.with(Cell::get) > 0;
    let taken_ring = ring && TAKEN_RING_DEPTH.with(Cell::get) > 0;
    let object_ring = ring && OBJECT_RING_DEPTH.with(Cell::get) > 0;
    CREATING.with(|c| {
        c.set(Some(Creating {
            bind,
            mem_flags,
            allocates,
            initial_data,
            ring,
            taken_ring,
            object_ring,
            registered: None,
            readback: false,
            decided: None,
            #[cfg(any(feature = "diagnostics", test))]
            size: 0,
        }))
    });
    OBJECT.with(|o| o.borrow_mut().take());
}

/// Why a candidate of the creation under way is not taken (diagnostics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Left {
    /// A ring member of a ring whose members are not taken.
    Ring,
    /// A readback ring.
    Readback,
    /// Its range is the GPU's in part already.
    Overlap,
}

#[cfg(feature = "diagnostics")]
const LEFTS: usize = 3;

/// The layer registers a buffer resource over `[start, start + len)`
/// (`crate::shadow::register`): if it is the buffer the title is creating
/// on this thread and the take's rule holds, the range is the GPU's from
/// now on (taken, with whether it has initial data); else, with the
/// class's rule of `crate::bufobj` holding, it is that object's
/// registration.
pub(crate) fn registering(start: usize, len: usize) -> crate::shadow::Registered {
    use crate::shadow::Registered;
    let Some(mut c) = CREATING.with(Cell::get) else { return Registered::Mirrored };
    if c.registered.is_some() {
        return Registered::Mirrored;
    }
    // A readback object (`crate::copyback::readbacks`), in either heap: the
    // readback mark and a GPU-write bind, memory the creation allocated.
    // The GPU's from now on; title memory gets what the lists declare
    // written, copied back behind their submissions. Its title bytes go up
    // once when its copy is made.
    if readback_object(&c) && len > 0 {
        let coherent = crate::regions::in_coherent(start, len);
        if (coherent || crate::regions::in_wc_heap(start, len)) && crate::regions::take(start, len) {
            c.registered = Some((start, len, true));
            c.readback = true;
            c.decided = Some(Err(crate::bufobj::Out::ReadbackObject));
            CREATING.with(|cell| cell.set(Some(c)));
            crate::copyback::readbacks::created(start, len, coherent);
            return Registered::Taken(true);
        }
    }
    let candidate = take_candidate(&c) && crate::regions::in_wc_heap(start, len);
    let left = if !candidate {
        None
    } else if let Some(why) = left_by_creation(&c) {
        Some(why)
    } else if !crate::regions::take(start, len) {
        Some(Left::Overlap)
    } else {
        None
    };
    let taken = candidate && left.is_none();
    c.registered = Some((start, len, taken));
    // A buffer object of `crate::bufobj` (the API's creation is its
    // registration). A taken buffer is left out of that class for its
    // GPU-write bind.
    let object = if taken {
        c.decided = Some(Err(crate::bufobj::Out::GpuWrite));
        None
    } else if c.allocates && len > 0 && buffer(&c) {
        let decided = crate::bufobj::decide(class_bind(&c), c.mem_flags, start, len);
        c.decided = Some(decided);
        decided.ok().map(|heap| crate::bufobj::Object::new(start, len, c.bind, c.mem_flags, heap, true, false))
    } else {
        None
    };
    CREATING.with(|cell| cell.set(Some(c)));
    #[cfg(feature = "diagnostics")]
    if let Some(why) = left {
        counts::add(counts::LEFT + why as usize, 1);
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = left;
    if let Some(object) = object {
        OBJECT.with(|o| *o.borrow_mut() = Some(object.clone()));
        return Registered::Uploaded(object);
    }
    if taken { Registered::Taken(c.initial_data) } else { Registered::Mirrored }
}

/// At the return of a creation that allocated `resource`'s memory: the
/// object of `crate::bufobj`'s class, if the creation made one,
/// goes into its registry at the start its registration gave (registered
/// now, with count x stride, if no resource of the API was), and objects
/// still registered over its memory whose release was not seen are let
/// go. Whether it is of the class and at the buffer's memory.
fn object_created(resource: &Resource) -> bool {
    let Some(mut c) = CREATING.with(Cell::get) else { return false };
    let object = match OBJECT.with(|o| o.borrow_mut().take()) {
        Some(object) => {
            if object.start != resource.memory {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    tracing::warn!(
                        registered = format_args!("{:#x}", object.start),
                        memory = format_args!("{:#x}", resource.memory),
                        "buffer objects: the resource registered inside a creation is not at the buffer's memory (said once)"
                    );
                });
            }
            Some(object)
        }
        None if c.registered.is_none() && resource.memory != 0 && resource.len > 0 && !resource.texture() => {
            let decided = crate::bufobj::decide(class_bind(&c), c.mem_flags, resource.memory, resource.len);
            c.decided = Some(decided);
            CREATING.with(|cell| cell.set(Some(c)));
            decided.ok().map(|heap| {
                let object =
                    crate::bufobj::Object::new(resource.memory, resource.len, c.bind, c.mem_flags, heap, false, false);
                crate::shadow::register_object(object.clone());
                object
            })
        }
        None => None,
    };
    // Diagnostics: the creation, with what became of it.
    #[cfg(feature = "diagnostics")]
    if crate::regions::in_wc_heap(resource.memory, 0) || crate::regions::in_coherent(resource.memory, 0) {
        use crate::bufobj::seen::Verdict;
        let verdict = match c.decided {
            Some(Ok(heap)) => Verdict::Registered(heap),
            Some(Err(why)) => Verdict::Out(why),
            None if resource.texture() => Verdict::Texture,
            None => Verdict::Undecided,
        };
        crate::bufobj::seen::seen(resource.memory, resource.len, false, verdict, object.as_deref());
    }
    let stale = match &object {
        Some(object) => crate::bufobj::created(object),
        None => crate::bufobj::allocated_over(resource.memory, resource.len),
    };
    for gone in stale {
        crate::shadow::let_go_object(&gone);
    }
    object.is_some_and(|o| o.start == resource.memory)
}

/// `gbuf_create_resource` returned (`ok`: it succeeded) on this thread: a
/// take inside a creation that failed is given back.
pub fn create_ended(ok: bool) {
    // An object registered inside a creation that failed: its resource's
    // release takes its entry out.
    OBJECT.with(|o| o.borrow_mut().take());
    let Some(c) = CREATING.with(Cell::take) else { return };
    #[cfg(feature = "diagnostics")]
    if crate::titlecensus::on()
        && let Some((predicted, made, bytes, registered)) = census_of(ok, &c)
    {
        crate::titlecensus::creation(predicted, made, bytes, registered);
    }
    if ok && let Some(Err(why)) = c.decided {
        crate::bufobj::left_out(why);
    }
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
            #[cfg(feature = "diagnostics")]
            {
                let class = usize::from(c.bind & 0x80 == 0) * 2 + usize::from(c.initial_data);
                counts::add(counts::TAKEN + class, 1);
                counts::add(counts::TAKEN_BYTES + class, len as u64);
                if c.ring {
                    TAKEN_RINGS.fetch_add(1, Relaxed);
                    TAKEN_RING_BYTES.fetch_add(len as u64, Relaxed);
                }
            }
            #[cfg(not(feature = "diagnostics"))]
            let _ = len;
        } else {
            crate::regions::untake(start);
            crate::shadow::let_go_taken(start as u64);
            #[cfg(feature = "diagnostics")]
            counts::add(counts::FAILED, 1);
        }
    } else if ok && c.registered.is_none() && c.allocates && take_bind(class_bind(&c)) && c.mem_flags & 3 <= 1 {
        // A candidate the layer registered no resource for.
        #[cfg(feature = "diagnostics")]
        counts::add(counts::UNREGISTERED, 1);
    }
}

/// `gbuf_create_resource` returned true for `resource` without allocating:
/// its memory is the caller's (the init's memory field). With the memory
/// starting in one of the two heaps, it is a candidate of `crate::bufobj`'s
/// class by the same rule as one that allocated
/// ([`crate::bufobj::decide`]: no GPU-write bind, no readback mark, all of it
/// in one heap), and two more: no resource of the API was registered
/// inside the creation (it stays a mirrored buffer, as before), and no
/// registered buffer or object holds a byte of it (an alias over a live
/// owner, whose events say when the bytes change; nothing is let go). In
/// the class it is registered at the return with count x stride, and its
/// release is seen at `gbuf_release` ([`buffer_releasing`]).
pub fn created_borrowed(resource: Resource) {
    use crate::bufobj::Out;
    if !BORROWED_RELEASES.load(Relaxed)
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
        crate::bufobj::decide(class_bind(&c), c.mem_flags, start, len).and_then(|heap| {
            if crate::shadow::meets_registered(start, len) || crate::bufobj::meets(start, len) {
                Err(Out::Over)
            } else {
                Ok(heap)
            }
        })
    };
    let object = decided.ok().map(|heap| crate::bufobj::Object::new(start, len, c.bind, c.mem_flags, heap, false, true));
    let decided = match &object {
        Some(object) if crate::bufobj::created_borrowed(object) => {
            crate::shadow::register_object(object.clone());
            decided
        }
        Some(_) => Err(Out::Over),
        None => decided,
    };
    if let Err(why) = decided {
        crate::bufobj::borrowed_out(why);
    }
    #[cfg(feature = "diagnostics")]
    {
        use crate::bufobj::seen::Verdict;
        let verdict = match decided {
            Ok(heap) => Verdict::Registered(heap),
            Err(why) => Verdict::Out(why),
        };
        crate::bufobj::seen::seen(start, len, true, verdict, object.as_deref().filter(|_| decided.is_ok()));
    }
}

/// Whether the releases of buffers on borrowed memory are seen
/// ([`buffer_releasing`]): without them none is registered.
static BORROWED_RELEASES: AtomicBool = AtomicBool::new(false);

/// The hook that tells [`buffer_releasing`] is placed.
pub fn borrowed_releases_seen() {
    BORROWED_RELEASES.store(true, Relaxed);
}

/// `gbuf_release(buffer)` is about to run for `resource`: if its memory is
/// borrowed (the creation did not allocate it, so `gbuf_release_parts`
/// is not told it), the object of `crate::bufobj` on it, if any, goes.
pub fn buffer_releasing(resource: Resource) {
    if resource.memory == 0 || resource.mem_flags & 4 != 0 {
        return;
    }
    if let Some(object) = crate::bufobj::released_borrowed(resource.memory) {
        crate::shadow::let_go_object(&object);
    }
    #[cfg(feature = "diagnostics")]
    crate::bufobj::seen::gone(resource.memory, true);
}

/// Where the title keeps what the ring functions read of the calling
/// thread, and nothing else: read by the open-lock diagnostic of the two
/// rings locked across the render frame (`crate::bufobj`, diagnostics).
#[derive(Clone, Copy, Debug)]
pub struct RingWatch {
    /// The slot of the thread's TLS array holding the title's static TLS
    /// block (`leonida_loader::title_tls_index`).
    pub tls_index: Option<u32>,
    /// The thread's flags byte in that block (+0x12D8) and the bits the
    /// ring functions test (6: the snapshot count, else the live one).
    pub flags_at: usize,
    pub flags_mask: u8,
    /// The live game tick count (a dword), and the pointer to the snapshot
    /// count, as addresses.
    pub live_counter: usize,
    pub snapshot_counter: usize,
}

/// The open-lock diagnostic's thread state is read as `watch` says (once,
/// before the title runs).
pub fn watch_rings(watch: RingWatch) {
    #[cfg(feature = "diagnostics")]
    crate::bufobj::rings::watch(watch);
    #[cfg(not(feature = "diagnostics"))]
    let _ = watch;
}

/// `gbuf_ring_lock_write` returned true on one of the two watched rings
/// (its global at image offset `name`, the ring object `ring`): `member`
/// the index of the member locked, if it is one of the `count` members
/// whose memory is `members`, and the ring's counter (ring+0x20) after the
/// lock. Diagnostics.
pub fn watched_ring_locked(name: usize, ring: usize, member: Option<u8>, members: [usize; 3], count: u8, counter: u64) {
    #[cfg(feature = "diagnostics")]
    crate::bufobj::rings::opened(name, ring, member, members, count, counter);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (name, ring, member, members, count, counter);
}

/// Whether `resource` is a taken buffer (its range is the GPU's).
fn is_taken(resource: &Resource) -> bool {
    resource.len > 0
        && crate::regions::touches_taken(resource.memory, resource.len)
        && crate::regions::in_taken(resource.memory, resource.len)
}

/// Read locks on taken buffers since the start (must be 0).
static READ_LOCKS_TAKEN: AtomicU64 = AtomicU64::new(0);

/// Ring members taken since the start, and their bytes (diagnostics).
#[cfg(feature = "diagnostics")]
static TAKEN_RINGS: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "diagnostics")]
static TAKEN_RING_BYTES: AtomicU64 = AtomicU64::new(0);

/// Creations over a taken buffer whose release was not seen, since the
/// start (must be 0): [`created`] gives the old one back.
static STALE_TAKES: AtomicU64 = AtomicU64::new(0);

/// Another title buffer was still registered over a buffer being taken,
/// and was let go (`crate::shadow::register`); `copy`: it had a host copy.
pub(crate) fn stale_entry(copy: bool) {
    #[cfg(feature = "diagnostics")]
    {
        counts::add(counts::STALE_ENTRIES, 1);
        counts::add(counts::STALE_COPIES, u64::from(copy));
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = copy;
}

// ----- The registry of the heap's buffers -----

/// A buffer the creation hook saw in the heap (read by the diagnostics).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) struct Buf {
    pub(crate) len: usize,
    pub(crate) bind: u16,
    pub(crate) initial_data: bool,
    /// Write locks opened on it.
    pub(crate) write_locks: u64,
    /// The GPU's from its creation ([`taking`]).
    pub(crate) taken: bool,
    /// Of a taken buffer: write locks closed, each sending it up whole.
    pub(crate) lock_uploads: u64,
    /// Made inside `gbuf_ring_fill`: a ring member.
    pub(crate) ring: bool,
    #[cfg(feature = "diagnostics")]
    pub(crate) chain: [u64; crate::writers::DEPTH],
    /// The check's hash of a taken ring member's title bytes and the events
    /// (write locks opened and closed) it was taken at; `None` inside when
    /// its bytes could not be read ([`check`]).
    #[cfg(feature = "diagnostics")]
    pub(crate) check: Option<(u64, Option<u64>)>,
}

/// By memory; they do not overlap.
static REGISTRY: Mutex<BTreeMap<usize, Buf>> = Mutex::new(BTreeMap::new());
/// Whether any creation was seen.
static ANY_BUFFER: AtomicBool = AtomicBool::new(false);

/// Whether the registry is kept: in diagnostics builds. Nothing but the
/// diagnostics reads it.
fn registry_on() -> bool {
    cfg!(feature = "diagnostics")
}

/// The registry of the heap's buffers.
pub(crate) fn registry() -> std::sync::MutexGuard<'static, BTreeMap<usize, Buf>> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the creation hook saw any buffer.
#[cfg(feature = "diagnostics")]
pub(crate) fn any_buffer() -> bool {
    ANY_BUFFER.load(Relaxed)
}

/// The buffers of `map` sharing a byte with `[from, to)`, by memory.
pub(crate) fn meeting(map: &BTreeMap<usize, Buf>, from: usize, to: usize) -> impl Iterator<Item = (usize, &Buf)> {
    let before = map.range(..from).next_back().filter(|(m, b)| *m + b.len > from);
    before.into_iter().chain(map.range(from..to)).map(|(&m, b)| (m, b))
}

/// A title resource as its object says (`rage_gpu_buffer`: mem_flags at
/// +0x10, memory at +0x18, count at +8 and stride at +0xC give `len`, the
/// bind flags at +0xE).
#[derive(Clone, Copy, Debug)]
pub struct Resource {
    pub mem_flags: u16,
    /// The bind flags (0x80: unordered access, written by shaders).
    /// Read by the diagnostics only (`crate::askwhy`).
    pub bind: u16,
    pub memory: usize,
    /// count * stride: the buffer's bytes.
    pub len: usize,
}

impl Resource {
    /// `mem_flags & 0x1F80` (format << 7) is 0x980 for textures; `tex_lock`
    /// and `tex_unlock` dispatch on it.
    fn texture(&self) -> bool {
        self.mem_flags & 0x1F80 == 0x980
    }

    /// Memory `gbuf_create_resource` allocated (bit 2), from the
    /// write-combined heap (cpu_kind 0 or 1).
    fn owned_here(&self) -> bool {
        self.mem_flags & 4 != 0 && self.mem_flags & 3 <= 1
    }
}

/// A title lock (`rage_tex_lock`: ptr +0, size +0x18, resource +0x30,
/// mode +0x3C) as it is at a call.
#[derive(Clone, Copy, Debug)]
pub struct Lock {
    pub ptr: usize,
    pub size: usize,
    /// 1 read, 2 write, 3 read-write, 4 discard, 5 no-overwrite.
    pub mode: u8,
    /// `None` for a null resource.
    pub resource: Option<Resource>,
}

/// Whether the registry holds the buffer at `memory` as a ring member (the census).
#[cfg(feature = "diagnostics")]
fn ring_member(memory: usize) -> bool {
    registry().get(&memory).is_some_and(|b| b.ring)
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

/// `tex_lock` returned true for `lock`: a lock that may write (any mode
/// but read) over the heap ends what is final there before the title has
/// its pointer, and is noted open.
pub fn locked(lock: Lock) {
    if lock.ptr == 0 || lock.size == 0 {
        return;
    }
    #[cfg(feature = "diagnostics")]
    if lock.mode == 1 {
        crate::titlecensus::read_locked(lock.ptr, lock.size);
    }
    // A readback object: a read lock finds the newest copy landed, counted
    // by what that is (`crate::copyback::readbacks`).
    if let Some(rb) = lock.resource.and_then(|r| crate::copyback::readbacks::at(r.memory)) {
        crate::copyback::readbacks::locked(&rb, lock.mode == 1);
        return;
    }
    // A buffer object of `crate::bufobj`: a read lock takes it out of the
    // class (the CPU reads GPU output there); a write lock is noted open on
    // it. Nothing is final in it.
    if let Some(object) = lock_object(&lock) {
        if lock.mode == 1 {
            object.leave(crate::bufobj::Leave::ReadLock);
        } else {
            crate::bufobj::lock_opened(&object);
        }
        return;
    }
    // A read lock on a buffer the GPU owns: the title reads GPU output
    // there, which title memory does not hold (must be 0).
    if lock.mode == 1 {
        if let Some(resource) = lock.resource
            && is_taken(&resource)
        {
            if READ_LOCKS_TAKEN.fetch_add(1, Relaxed) == 0 {
                tracing::warn!(
                    memory = format_args!("{:#x}", resource.memory),
                    len = resource.len,
                    bind = format_args!("{:#x}", resource.bind),
                    "a read lock on a buffer the GPU owns: the title reads GPU output that \
                     title memory does not hold (said once; counted)"
                );
            }
        }
        return;
    }
    let Some(end) = lock.ptr.checked_add(lock.size) else { return };
    if !crate::regions::meets_wc_heap(lock.ptr, lock.size) {
        return;
    }
    #[cfg(feature = "diagnostics")]
    if crate::titlecensus::on()
        && let Some(resource) = lock.resource
        && is_taken(&resource)
    {
        crate::titlecensus::taken_lock_opened(resource.memory, ring_member(resource.memory));
    }
    crate::finals::end(lock.ptr, end, Ended::LockOpened);
    #[cfg(feature = "diagnostics")]
    {
        counts::add(counts::LOCKS, 1);
        forget_ended(lock.ptr, end);
    }
    if registry_on()
        && let Some(resource) = lock.resource
        && let Some(b) = registry().get_mut(&resource.memory)
    {
        b.write_locks += 1;
        #[cfg(feature = "diagnostics")]
        if b.taken {
            counts::add(counts::TAKEN_LOCKS, 1);
        }
    }
    let mut open = open();
    let entry = open.entry(lock.ptr).or_insert(Open { end, openers: 0 });
    entry.end = entry.end.max(end);
    entry.openers += 1;
}

/// The buffer object of `crate::bufobj`'s class that `lock` is on: the
/// object at the lock's resource's memory, else the one holding its
/// pointer.
fn lock_object(lock: &Lock) -> Option<std::sync::Arc<crate::bufobj::Object>> {
    let object = lock
        .resource
        .and_then(|resource| crate::bufobj::at(resource.memory))
        .or_else(|| crate::bufobj::holding(lock.ptr))?;
    object.in_class().then_some(object)
}

/// Why an unlock in the heap made nothing final (diagnostics).
#[derive(Clone, Copy)]
#[repr(u8)]
enum NotFinal {
    /// No lock was seen open at its pointer (a lock that failed).
    NoLock,
    /// Another lock on the range is still open.
    StillOpen,
    /// Not a write lock (mode other than 2).
    NotWrite,
    /// A texture.
    Texture,
    /// Not memory the buffer owns from this heap, or the range lies
    /// outside the buffer or the heap.
    NotOwned,
}

#[cfg(feature = "diagnostics")]
const NOT_FINALS: usize = 5;

/// `tex_unlock(lock)` is about to run: the end of a write window. The
/// locked part of the buffer becomes final with a new generation if
/// nothing says otherwise ([`NotFinal`]).
pub fn unlocking(lock: Lock) {
    if lock.ptr == 0 || lock.size == 0 {
        return;
    }
    #[cfg(feature = "diagnostics")]
    if lock.mode != 1 {
        crate::titlecensus::write_lock_closed(lock.ptr, lock.size);
    }
    // A readback object: a CPU write found at the close goes up whole.
    if let Some(rb) = lock.resource.and_then(|r| crate::copyback::readbacks::at(r.memory)) {
        crate::copyback::readbacks::closing(&rb);
        return;
    }
    // Read locks never open an entry in `OPEN` (`locked` returns early for
    // `mode == 1`), so unlocking one must not decrement or remove an active
    // write lock at the same pointer.
    if lock.mode == 1 {
        return;
    }
    // A buffer object of `crate::bufobj`: the whole object goes up from
    // title memory, whether the lock's opening was seen or not; before its
    // first use nothing does.
    if let Some(object) = lock_object(&lock) {
        crate::bufobj::lock_closing(&object);
        let how = crate::shadow::object_written(&object);
        crate::bufobj::closed(&object, how);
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
    // A taken buffer: no final range; the whole buffer goes up from title
    // memory to its copy ahead of the next submission.
    if seen.is_some() && is_taken(&resource) {
        let now = crate::shadow::taken_written(resource.memory as u64);
        if registry_on()
            && let Some(b) = registry().get_mut(&resource.memory)
        {
            b.lock_uploads += 1;
        }
        #[cfg(feature = "diagnostics")]
        if crate::titlecensus::on() {
            // (Told apart by where the buffer lies: in a card region its copy is its own
            // bytes and nothing is sent, but for a copy whose placement there was refused.)
            let region = crate::regions::meets_card_region(resource.memory, resource.len);
            crate::titlecensus::taken_lock_closed(resource.memory, resource.len, ring_member(resource.memory), region);
        }
        // The member's bytes as the close leaves them (diagnostics).
        #[cfg(feature = "diagnostics")]
        check::now(resource.memory);
        #[cfg(feature = "diagnostics")]
        counts::add(if now.is_some() { counts::TAKEN_UNLOCKS } else { counts::TAKEN_UNLOCKS_LOST }, 1);
        #[cfg(not(feature = "diagnostics"))]
        let _ = now;
        return;
    }
    let (start, end) = (
        lock.ptr.max(resource.memory),
        lock.ptr.saturating_add(lock.size).min(resource.memory.saturating_add(resource.len)),
    );
    let why = match seen {
        None => Some(NotFinal::NoLock),
        Some(false) => Some(NotFinal::StillOpen),
        _ if lock.mode != 2 => Some(NotFinal::NotWrite),
        _ if resource.texture() => Some(NotFinal::Texture),
        _ if !resource.owned_here() || start >= end || !crate::regions::in_wc_heap(start, end - start) => {
            Some(NotFinal::NotOwned)
        }
        _ => None,
    };
    match why {
        Some(why) => {
            #[cfg(feature = "diagnostics")]
            counts::add(counts::NOT_FINAL + why as usize, 1);
            #[cfg(not(feature = "diagnostics"))]
            let _ = why;
        }
        None => {
            crate::finals::make(Class::WcHeap, start, end, resource.memory, "an unlock");
            #[cfg(feature = "diagnostics")]
            {
                counts::add(counts::UNLOCK_FINAL, 1);
                counts::add(counts::UNLOCK_FINAL_BYTES, (end - start) as u64);
                forget_ended(start, end);
            }
        }
    }
}

/// `gbuf_create_resource` returned true for `resource`, having allocated
/// its memory; `initial_data`: it copied initial data in. With it the
/// buffer is final with a new generation; without, what is final there
/// ends (a fresh allocation: a final range there was another buffer's,
/// which [`released`] should have ended).
pub fn created(resource: Resource, initial_data: bool) {
    // A buffer object of `crate::bufobj`: no final range is made for it.
    let uploaded = object_created(&resource);
    let mine = stale_takes(&resource);
    if resource.memory == 0 || resource.len == 0 || !resource.owned_here() {
        return;
    }
    let Some(end) = resource.memory.checked_add(resource.len) else { return };
    if !crate::regions::in_wc_heap(resource.memory, resource.len) {
        return;
    }
    #[cfg(feature = "diagnostics")]
    forget_ended(resource.memory, end);
    let taken = mine.is_some() && crate::regions::in_taken(resource.memory, resource.len);
    let ring = CREATING.with(Cell::get).is_some_and(|c| c.ring);
    if registry_on() {
        let mut map = registry();
        let gone: Vec<usize> = meeting(&map, resource.memory, end).map(|(m, _)| m).collect();
        for m in gone {
            map.remove(&m);
        }
        map.insert(
            resource.memory,
            Buf {
                len: resource.len,
                bind: resource.bind,
                initial_data,
                write_locks: 0,
                taken,
                lock_uploads: 0,
                ring,
                #[cfg(feature = "diagnostics")]
                chain: crate::writers::title_chain(),
                #[cfg(feature = "diagnostics")]
                check: None,
            },
        );
        ANY_BUFFER.store(true, Relaxed);
    }
    // A taken ring member's bytes as its creation leaves them (diagnostics).
    #[cfg(feature = "diagnostics")]
    if taken && ring {
        check::now(resource.memory);
    }
    // A taken buffer and a buffer object have no final range: nothing
    // refreshes their copies.
    if taken || uploaded {
        crate::finals::end(resource.memory, end, Ended::Allocated);
        return;
    }
    if initial_data {
        crate::finals::make(Class::WcHeap, resource.memory, end, resource.memory, "a creation with initial data");
        #[cfg(feature = "diagnostics")]
        {
            counts::add(counts::CREATE_FINAL, 1);
            counts::add(counts::CREATE_FINAL_BYTES, resource.len as u64);
        }
    } else {
        crate::finals::end(resource.memory, end, Ended::Allocated);
        #[cfg(feature = "diagnostics")]
        counts::add(counts::CREATE_PLAIN, 1);
    }
}

/// `gbuf_release_parts` is about to give the buffer memory at `memory`
/// (cpu_kind `cpu_kind`) back to its heap: the buffer's final ranges end.
pub fn released(memory: usize, cpu_kind: u8) {
    if memory == 0 {
        return;
    }
    // A buffer object of `crate::bufobj` (either heap, in the class or
    // not): its entry goes, however it was registered.
    if let Some(object) = crate::bufobj::released(memory) {
        crate::shadow::let_go_object(&object);
    }
    #[cfg(feature = "diagnostics")]
    crate::bufobj::seen::gone(memory, false);
    // A readback object (either heap): no longer the GPU's.
    if crate::copyback::readbacks::released(memory) {
        crate::regions::untake(memory);
        crate::shadow::let_go_taken(memory as u64);
        // (Its copy is a taken one too: the census noted its uses.)
        #[cfg(feature = "diagnostics")]
        crate::titlecensus::taken_gone(memory);
        if registry_on() {
            registry().remove(&memory);
        }
        return;
    }
    if cpu_kind > 1 {
        return;
    }
    if crate::regions::untake(memory) {
        crate::shadow::let_go_taken(memory as u64);
        #[cfg(feature = "diagnostics")]
        crate::titlecensus::taken_gone(memory);
        #[cfg(feature = "diagnostics")]
        counts::add(counts::TAKEN_RELEASED, 1);
    }
    if registry_on() {
        registry().remove(&memory);
    }
    #[cfg(feature = "diagnostics")]
    {
        counts::add(counts::RELEASES, 1);
        let mut ended = ended_notes();
        let gone: Vec<usize> =
            ended.range(memory..).take_while(|(_, v)| v.1 == memory).map(|(&s, _)| s).collect();
        for s in gone {
            ended.remove(&s);
        }
    }
    crate::finals::end_origin(Class::WcHeap, memory, Ended::BufferReleased);
}

/// Whether the census of the release path follows the release of a parts
/// record whose memory field reads `memory`, of cpu_kind `cpu_kind`: memory
/// of the heap's kinds (0 or 1), as [`released`] tests.
#[cfg(any(feature = "diagnostics", test))]
fn release_followed(memory: usize, cpu_kind: u8) -> bool {
    memory != 0 && cpu_kind <= 1
}

/// Runs `original`, the title's `gbuf_release_parts` as it was, for a parts
/// record whose memory field reads `memory` (cpu_kind `cpu_kind`), and gives
/// back what it returned. In diagnostics builds the census of the release
/// path (`LEONIDA_TITLE_REBAR_CENSUS`) counts the frees of that memory made
/// on this thread while it runs ([`heap_free_followed`]).
#[inline]
pub fn parts_release_followed(memory: usize, cpu_kind: u8, original: impl FnOnce() -> u64) -> u64 {
    #[cfg(feature = "diagnostics")]
    crate::titlecensus::release_began(memory, release_followed(memory, cpu_kind));
    #[cfg(not(feature = "diagnostics"))]
    let _ = (memory, cpu_kind);
    let returned = original();
    #[cfg(feature = "diagnostics")]
    crate::titlecensus::release_ended();
    returned
}

/// Runs `original`, the heap's free function as it was, for the allocation
/// at `at`, and passes back what it left in `rax` untouched (the function
/// sets no return value: what it leaves there is a register's leftover).
/// In diagnostics builds the census of the release path keeps the address
/// and, as information only, that value.
#[inline]
pub fn heap_free_followed(at: usize, original: impl FnOnce() -> u64) -> u64 {
    let left = original();
    #[cfg(feature = "diagnostics")]
    crate::titlecensus::heap_freed(at, left);
    #[cfg(not(feature = "diagnostics"))]
    let _ = at;
    left
}

/// At the return of a creation that allocated `resource`'s memory (mem_flags
/// bit 2: `gbuf_create_resource` sets it only when it allocates),
/// in either heap: the take this
/// creation made, if any ([`registering`]), returned. Takes exist only in
/// the write-combined heap (taken buffers, readback objects) and the
/// coherent heap (readback objects), and the title allocates a buffer's
/// memory only from memory no live buffer holds; so another take still
/// standing over memory just allocated is one whose release was not seen:
/// the title has handed its memory out again, and it is given back
/// (counted; must not happen). A creation that did not allocate may lie
/// over a take rightly (its memory is the caller's), and is left alone.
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
                "a buffer was created over a buffer the GPU owns whose release was not seen: the old one is given \
                 back (said once; counted)"
            );
        }
    }
    mine
}

/// Diagnostics: the heap's final ranges a write of ours ended, by start:
/// (end, the buffer's memory), until an event or a lock over them.
#[cfg(feature = "diagnostics")]
static ENDED: Mutex<BTreeMap<usize, (usize, usize)>> = Mutex::new(BTreeMap::new());

#[cfg(feature = "diagnostics")]
fn ended_notes() -> std::sync::MutexGuard<'static, BTreeMap<usize, (usize, usize)>> {
    ENDED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Diagnostics: a write of ours ended `f` (`crate::finals`).
#[cfg(feature = "diagnostics")]
pub(crate) fn ended_by_us(f: &crate::finals::Final) {
    ended_notes().insert(f.start, (f.end, f.origin));
}

/// Diagnostics: notes of ended ranges sharing a byte with `[from, to)`
/// are gone (an event or a lock there).
#[cfg(feature = "diagnostics")]
fn forget_ended(from: usize, to: usize) {
    let mut ended = ended_notes();
    let gone: Vec<usize> = ended.range(..to).rev().take_while(|(_, v)| v.0 > from).map(|(&s, _)| s).collect();
    for s in gone {
        ended.remove(&s);
    }
}

/// Diagnostics: the bytes of `[from, to)` inside the ranges of `map`
/// (by start, apart; `end_of` gives each one's end).
#[cfg(feature = "diagnostics")]
fn inside<V>(map: &BTreeMap<usize, V>, from: usize, to: usize, end_of: impl Fn(&V) -> usize) -> usize {
    map.range(..to)
        .rev()
        .take_while(|(_, v)| end_of(*v) > from)
        .map(|(&s, v)| end_of(v).min(to) - s.max(from))
        .sum()
}

/// Diagnostics (`crate::askwhy`): per piece of `pieces` (in order, apart,
/// in the heap), its bytes in final ranges of the heap, inside an open
/// lock, and ended by a write of ours since their event. Each lock is
/// taken once for all of them.
#[cfg(feature = "diagnostics")]
pub(crate) fn states(pieces: &[(usize, usize)]) -> Vec<[usize; 3]> {
    let (Some(&(from, _)), Some(&(_, to))) = (pieces.first(), pieces.last()) else {
        return Vec::new();
    };
    let finals: Vec<(usize, usize)> = crate::finals::meeting(from, to)
        .iter()
        .filter(|f| f.class == Class::WcHeap)
        .map(|f| (f.start, f.end))
        .collect();
    let finals: BTreeMap<usize, usize> = finals.into_iter().collect();
    let open = open();
    let ended = ended_notes();
    pieces
        .iter()
        .map(|&(a, b)| [inside(&finals, a, b, |&e| e), inside(&open, a, b, |v| v.end), inside(&ended, a, b, |v| v.0)])
        .collect()
}

/// Diagnostics: a refresh of a host copy over `gaps` (where no shader
/// writes, in order): its bytes in the heap are counted by class (final
/// and held by the copy, final and not held, inside an open lock, ended by
/// a write of ours since their event, never had an event).
#[cfg(feature = "diagnostics")]
pub(crate) fn refresh(held: &crate::finals::Held, gaps: &[(usize, usize)]) {
    use counts::*;
    let mut bytes = [0usize; 5];
    let mut by_holder = [[0usize; 3]; HOLDERS];
    let mut met = false;
    for &(from, to) in gaps {
        for (a, b) in crate::regions::wc_heap_parts(from, to) {
            met = true;
            let mut at = a;
            let mut plain: Vec<(usize, usize)> = Vec::new();
            for f in crate::finals::meeting(a, b) {
                let (x, y) = (f.start.max(a), f.end.min(b));
                if at < x {
                    plain.push((at, x));
                }
                if f.class == Class::WcHeap {
                    let held = held.holds(&f, x, y);
                    bytes[0] += held;
                    bytes[1] += (y - x) - held;
                } else {
                    plain.push((x, y));
                }
                at = y;
            }
            if at < b {
                plain.push((at, b));
            }
            let parts: Vec<(usize, usize, Holder)> = plain.iter().flat_map(|&(x, y)| holders(x, y)).collect();
            let open = open();
            let ended = ended_notes();
            for (x, y, holder) in parts {
                let o = inside(&open, x, y, |v| v.end);
                let e = inside(&ended, x, y, |v| v.0);
                let n = (y - x).saturating_sub(o + e);
                bytes[2] += o;
                bytes[3] += e;
                bytes[4] += n;
                for (i, v) in [o, e, n].into_iter().enumerate() {
                    by_holder[holder as usize][i] += v;
                }
            }
        }
    }
    if !met {
        return;
    }
    add(REFRESHES, 1);
    for (i, &n) in bytes.iter().enumerate() {
        add(REFRESH_BYTES + i, n as u64);
    }
    let total: usize = bytes.iter().sum();
    if total > 0 && bytes[0] == total {
        add(REFRESHES_HELD, 1);
    }
    if bytes[2] > 0 {
        add(REFRESHES_OPEN, 1);
    }
    if total > 0 && bytes[4] == total {
        add(REFRESHES_NEVER, 1);
    }
    for (h, asked) in by_holder.iter().enumerate() {
        for (i, &n) in asked.iter().enumerate() {
            add(HOLDER_BYTES + 3 * h + i, n as u64);
        }
        if asked.iter().any(|&n| n > 0) {
            add(HOLDER_REFRESHES + h, 1);
        }
    }
}

/// What a byte of the heap a refresh asked about lies in (diagnostics), by
/// the registry of the heap's buffers.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
#[repr(u8)]
enum Holder {
    /// A ring member with a GPU-write bind (left to title memory: the
    /// taken ones are never refreshed).
    GpuWriteRing = 0,
    /// Another ring member.
    Ring = 1,
    /// A buffer that is no ring member.
    Buffer = 2,
    /// No buffer the creation hook saw.
    Nothing = 3,
}

#[cfg(feature = "diagnostics")]
const HOLDERS: usize = 4;

/// Diagnostics: `[from, to)` split by what its bytes lie in.
#[cfg(feature = "diagnostics")]
fn holders(from: usize, to: usize) -> Vec<(usize, usize, Holder)> {
    let map = registry();
    let mut out = Vec::new();
    let mut at = from;
    for (m, b) in meeting(&map, from, to) {
        let (x, y) = (m.max(from), (m + b.len).min(to));
        if at < x {
            out.push((at, x, Holder::Nothing));
        }
        let holder = match (b.ring, take_bind(b.bind)) {
            (true, true) => Holder::GpuWriteRing,
            (true, false) => Holder::Ring,
            _ => Holder::Buffer,
        };
        out.push((x, y, holder));
        at = y;
    }
    if at < to {
        out.push((at, to, Holder::Nothing));
    }
    out
}

#[cfg(feature = "diagnostics")]
mod counts {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use super::{HOLDERS, LEFTS, NOT_FINALS};

    pub(super) const LOCKS: usize = 0;
    pub(super) const UNLOCK_FINAL: usize = 1;
    pub(super) const UNLOCK_FINAL_BYTES: usize = 2;
    /// By `NotFinal` ([`NOT_FINALS`]).
    pub(super) const NOT_FINAL: usize = 3;
    pub(super) const CREATE_FINAL: usize = NOT_FINAL + NOT_FINALS;
    pub(super) const CREATE_FINAL_BYTES: usize = CREATE_FINAL + 1;
    pub(super) const CREATE_PLAIN: usize = CREATE_FINAL_BYTES + 1;
    pub(super) const RELEASES: usize = CREATE_PLAIN + 1;
    /// Refreshes over the heap, and their bytes by class (five: final and
    /// held, final and not held, inside an open lock, ended by a write of
    /// ours, never had an event).
    pub(super) const REFRESHES: usize = RELEASES + 1;
    pub(super) const REFRESH_BYTES: usize = REFRESHES + 1;
    /// Refreshes all of whose bytes were final and held; with bytes inside
    /// an open lock; all of whose bytes never had an event.
    pub(super) const REFRESHES_HELD: usize = REFRESH_BYTES + 5;
    pub(super) const REFRESHES_OPEN: usize = REFRESHES_HELD + 1;
    pub(super) const REFRESHES_NEVER: usize = REFRESHES_OPEN + 1;
    /// Taken buffers ([`super::taking`]) by class (unordered-access bind
    /// without initial data, with; copy-destination bind without, with):
    /// count, then bytes.
    pub(super) const TAKEN: usize = REFRESHES_NEVER + 1;
    pub(super) const TAKEN_BYTES: usize = TAKEN + 4;
    /// Candidates left to the CPU's side, by `Left` ([`LEFTS`]).
    pub(super) const LEFT: usize = TAKEN_BYTES + 4;
    /// Takes given back: the creation failed.
    pub(super) const FAILED: usize = LEFT + LEFTS;
    /// Candidates the layer registered no resource for.
    pub(super) const UNREGISTERED: usize = FAILED + 1;
    /// Registrations of other buffers over a buffer being taken, let go;
    /// those of them with a host copy made.
    pub(super) const STALE_ENTRIES: usize = UNREGISTERED + 1;
    pub(super) const STALE_COPIES: usize = STALE_ENTRIES + 1;
    /// Write locks opened on taken buffers; closed, sending the buffer up
    /// (now, or when its copy is made); closed with no taken buffer
    /// registered (nothing sent).
    pub(super) const TAKEN_LOCKS: usize = STALE_COPIES + 1;
    pub(super) const TAKEN_UNLOCKS: usize = TAKEN_LOCKS + 1;
    pub(super) const TAKEN_UNLOCKS_LOST: usize = TAKEN_UNLOCKS + 1;
    /// Taken buffers released.
    pub(super) const TAKEN_RELEASED: usize = TAKEN_UNLOCKS_LOST + 1;
    /// The asked bytes of the refreshes (inside an open lock, ended by a
    /// write of ours, never had an event) by the buffer they lie in
    /// (`Holder`, [`HOLDERS`] x 3), and the refreshes with asked bytes in
    /// each.
    pub(super) const HOLDER_BYTES: usize = TAKEN_RELEASED + 1;
    pub(super) const HOLDER_REFRESHES: usize = HOLDER_BYTES + 3 * HOLDERS;
    pub(super) const N: usize = HOLDER_REFRESHES + HOLDERS;

    pub(super) static FRAME: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

    pub(super) fn add(what: usize, n: u64) {
        FRAME[what].fetch_add(n, Relaxed);
    }
}

/// The frame lines (diagnostics; `crate::finals::report`).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    use crate::finals::Reader;
    use crate::finals::counts::*;
    use std::sync::atomic::Ordering::Relaxed;
    let c = take(Class::WcHeap);
    let w: [u64; counts::N] = std::array::from_fn(|i| counts::FRAME[i].swap(0, Relaxed));
    let per = |i: usize| c[i] as f64 / frames;
    let mb = |i: usize| c[i] as f64 / 1e6 / frames;
    let wper = |i: usize| w[i] as f64 / frames;
    let wmb = |i: usize| w[i] as f64 / 1e6 / frames;
    let (now, now_bytes) = now(Class::WcHeap);
    let open = open().len();
    tracing::debug!(
        "  write-combined heap: now {} final ranges, {:.1} MB, {} write locks open; per frame \
         made final: by an unlock {:.1} ({:.2} MB), by a creation with initial data {:.1} ({:.2} MB); {:.1} write \
         locks opened; unlocks made nothing final: no lock seen {:.1}, another lock still open {:.1}, not a write \
         lock {:.1}, a texture {:.1}, not a buffer owned in the heap {:.1}; {:.1} creations without initial data, \
         {:.1} releases",
        now,
        now_bytes as f64 / 1e6,
        open,
        wper(counts::UNLOCK_FINAL),
        wmb(counts::UNLOCK_FINAL_BYTES),
        wper(counts::CREATE_FINAL),
        wmb(counts::CREATE_FINAL_BYTES),
        wper(counts::LOCKS),
        wper(counts::NOT_FINAL + NotFinal::NoLock as usize),
        wper(counts::NOT_FINAL + NotFinal::StillOpen as usize),
        wper(counts::NOT_FINAL + NotFinal::NotWrite as usize),
        wper(counts::NOT_FINAL + NotFinal::Texture as usize),
        wper(counts::NOT_FINAL + NotFinal::NotOwned as usize),
        wper(counts::CREATE_PLAIN),
        wper(counts::RELEASES),
    );
    tracing::debug!(
        "  write-combined heap per frame, final ranges ended by: an event over them {:.1}, a write lock opened {:.1}, \
         the buffer's release {:.1}, a fresh allocation over them {:.2} (expected 0), a copy-back of shader writes \
         {:.2}, another write of ours {:.2}; {:.2} remaps of the runtime's over final ranges (nothing ended); since \
         the start {} ranges ended by copy-backs (final ranges the GPU wrote)",
        per(ENDED + Ended::Replaced as usize),
        per(ENDED + Ended::LockOpened as usize),
        per(ENDED + Ended::BufferReleased as usize),
        per(ENDED + Ended::Allocated as usize),
        per(ENDED + Ended::CopiedBack as usize),
        per(ENDED + Ended::Written as usize),
        per(REMAPS),
        ever(Class::WcHeap, EVER_COPIED_BACK),
    );
    tracing::debug!(
        "  write-combined heap per frame, refreshes of host copies over it: {:.0}, their bytes (where no shader \
         writes) by class: final and held, passed over {:.2} MB; final, copied once {:.2} MB; inside an open lock \
         {:.2} MB; ended by a write of ours since their event {:.2} MB; never had an event {:.2} MB; refreshes all \
         final and held {:.0}, with bytes inside an open lock {:.0}, all never had an event {:.0}; not asked and not \
         copied because final: buffer refreshes {:.0} pieces {:.2} MB ({:.0} refreshes with nothing else to do), root \
         views by size {:.0} pieces {:.2} MB; copied once: buffer refreshes {:.0} ({:.2} MB), root views by size {:.0} \
         ({:.2} MB); read from title memory inside final ranges: buffer refreshes and root views by size {:.2} MB, once per generation {:.2} MB, by \
         the check {:.2} MB",
        wper(counts::REFRESHES),
        wmb(counts::REFRESH_BYTES),
        wmb(counts::REFRESH_BYTES + 1),
        wmb(counts::REFRESH_BYTES + 2),
        wmb(counts::REFRESH_BYTES + 3),
        wmb(counts::REFRESH_BYTES + 4),
        wper(counts::REFRESHES_HELD),
        wper(counts::REFRESHES_OPEN),
        wper(counts::REFRESHES_NEVER),
        per(SKIPS),
        mb(SKIP_BYTES),
        per(SKIPPED_WHOLE),
        per(SKIPS + 1),
        mb(SKIP_BYTES + 1),
        per(UPLOADS),
        mb(UPLOAD_BYTES),
        per(UPLOADS + 1),
        mb(UPLOAD_BYTES + 1),
        mb(READ_INSIDE + Reader::Refresh as usize) + mb(READ_INSIDE + Reader::BySize as usize),
        mb(READ_INSIDE + Reader::Once as usize),
        mb(READ_INSIDE + Reader::Check as usize),
    );
    let holder = |h: Holder| {
        let at = counts::HOLDER_BYTES + 3 * h as usize;
        format!(
            "{:.0} refreshes, {:.2} / {:.2} / {:.2} MB",
            wper(counts::HOLDER_REFRESHES + h as usize),
            wmb(at),
            wmb(at + 1),
            wmb(at + 2)
        )
    };
    tracing::debug!(
        "  write-combined heap per frame, the bytes those refreshes asked about (inside an open lock / ended by a write \
         of ours since their event / never had an event) by what they lie in: ring members with a GPU-write bind left \
         to title memory {}; other ring members {}; buffers that are no ring member {}; no buffer the creation hook saw \
         {}",
        holder(Holder::GpuWriteRing),
        holder(Holder::Ring),
        holder(Holder::Buffer),
        holder(Holder::Nothing),
    );
    if crate::finals::check::on(Class::WcHeap) {
        tracing::debug!(
            "  write-combined heap checked (LEONIDA_WCHEAP_FINAL_CHECK) per frame: {:.0} ranges checksummed again \
             ({:.1} MB read for checksums in all); since the start {} ranges whose title bytes changed while final \
             with no lock open (expected 0), {} whose bytes could not be read at their first copy (not checked)",
            per(CHECKS),
            mb(CHECK_BYTES),
            ever(Class::WcHeap, EVER_CHANGED),
            ever(Class::WcHeap, EVER_UNREADABLE),
        );
    }
    report_taken(frames, &w);
    crate::bufobj::report(frames);
}

/// The lines of the buffers the GPU writes.
#[cfg(feature = "diagnostics")]
fn report_taken(frames: f64, w: &[u64; counts::N]) {
    use counts::*;
    let wper = |i: usize| w[i] as f64 / frames;
    let wmb = |i: usize| w[i] as f64 / 1e6 / frames;
    let taken: u64 = (0..4).map(|i| w[TAKEN + i]).sum();
    let taken_bytes: u64 = (0..4).map(|i| w[TAKEN_BYTES + i]).sum();
    // The uploads since the start; per frame against the last report.
    static LAST: Mutex<[u64; 5]> = Mutex::new([0; 5]);
    let ups: [u64; 5] = std::array::from_fn(|i| crate::shadow::OWNED_UPLOADS[i].load(Relaxed));
    let up = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let d: [u64; 5] = std::array::from_fn(|i| ups[i] - last[i]);
        *last = ups;
        d
    };
    let [copies, copy_bytes] = crate::shadow::taken_copies();
    let [ranges, range_bytes] = crate::regions::taken_now();
    tracing::debug!(
        "  write-combined heap, buffers the GPU writes per frame: taken {:.1} ({:.2} MB): \
         unordered-access bind without initial data {:.1} ({:.2} MB), with {:.1} ({:.2} MB), copy-destination bind \
         without {:.1} ({:.2} MB), with {:.1} ({:.2} MB); left to title memory: ring members {:.1}, readback rings \
         {:.1}, over a range the GPU owns already {:.1}; takes given back (creation \
         failed) {:.1}; candidates with no resource registered {:.1}; found at the take: other buffers' registrations \
         over it {:.1}, with a host copy made {:.1}; uploads from title memory to the copies: first (initial data, or \
         a write before the copy) {:.1} ({:.2} MB), at a write lock's close {:.1} ({:.2} MB), with no upload buffer \
         {:.1}; write locks on taken buffers opened {:.1}, closed {:.1}, closed with no buffer registered {:.1}; \
         released {:.1}; read locks on taken buffers since the start {} (expected 0); creations over a taken buffer whose release was \
         not seen since the start {} (expected 0); now {} taken ranges ({:.1} MB), \
         {} copies holding {:.1} MB of the card's memory (the first uploads, the taken ranges and the copies include \
         the readback objects of both heaps); ring members of the rings whose members are taken (the \
         shallow-water rings, the ray-tracing instance rings, ring 14AB1A5A8+0x10, the per-view record writer's ring, ring 1498FB580) \
         taken since the start {} ({:.2} MB), now {} live",
        taken as f64 / frames,
        taken_bytes as f64 / 1e6 / frames,
        wper(TAKEN),
        wmb(TAKEN_BYTES),
        wper(TAKEN + 1),
        wmb(TAKEN_BYTES + 1),
        wper(TAKEN + 2),
        wmb(TAKEN_BYTES + 2),
        wper(TAKEN + 3),
        wmb(TAKEN_BYTES + 3),
        wper(LEFT + Left::Ring as usize),
        wper(LEFT + Left::Readback as usize),
        wper(LEFT + Left::Overlap as usize),
        wper(FAILED),
        wper(UNREGISTERED),
        wper(STALE_ENTRIES),
        wper(STALE_COPIES),
        up[0] as f64 / frames,
        up[1] as f64 / 1e6 / frames,
        up[2] as f64 / frames,
        up[3] as f64 / 1e6 / frames,
        up[4] as f64 / frames,
        wper(TAKEN_LOCKS),
        wper(TAKEN_UNLOCKS),
        wper(TAKEN_UNLOCKS_LOST),
        wper(TAKEN_RELEASED),
        READ_LOCKS_TAKEN.load(Relaxed),
        STALE_TAKES.load(Relaxed),
        ranges,
        range_bytes as f64 / 1e6,
        copies,
        copy_bytes as f64 / 1e6,
        TAKEN_RINGS.load(Relaxed),
        TAKEN_RING_BYTES.load(Relaxed) as f64 / 1e6,
        registry().values().filter(|b| b.taken && b.ring).count(),
    );
    check::report(frames);
    // The live taken buffers sent up most at write locks' close.
    let mut top: Vec<(usize, usize, u16, u64, String)> = registry()
        .iter()
        .filter(|(_, b)| b.taken && b.lock_uploads > 0)
        .map(|(&m, b)| (m, b.len, b.bind, b.lock_uploads, crate::writers::chain_text(&b.chain)))
        .collect();
    if !top.is_empty() {
        top.sort_by(|a, b| b.3.cmp(&a.3));
        let total = top.len();
        top.truncate(10);
        let rows: Vec<String> = top
            .iter()
            .map(|(m, len, bind, n, chain)| format!("{m:#x} {len} bytes bind {bind:#x}: {n}, created by {chain}"))
            .collect();
        tracing::debug!(
            "  write-combined heap, taken buffers now live sent up whole at write locks' close since their creation \
             ({total} buffers; the 10 most): {}",
            rows.join("; ")
        );
    }
}

/// Diagnostics builds, for the taken
/// ring members: their title bytes change only at their events. The CPU
/// writes them only inside write locks (the instance rings, the rings of
/// `gbuf_ring_create_rw_uav3_q`) or not at all after the creation (the
/// shallow-water rings), and shaders' writes stay
/// on the card, so a hash of the title bytes taken at the creation and at
/// each write lock's close holds until the next event; the whole set is
/// hashed again once a frame where no write lock is open. A difference is
/// a CPU write with no event, said once per creation chain.
#[cfg(feature = "diagnostics")]
pub(crate) mod check {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use super::{inside, open, registry};

    static CHECKS: AtomicU64 = AtomicU64::new(0);
    static CHECK_BYTES: AtomicU64 = AtomicU64::new(0);
    static CHANGED: AtomicU64 = AtomicU64::new(0);
    static UNREADABLE: AtomicU64 = AtomicU64::new(0);
    /// Reads not made in the card region since the start.
    static SKIPPED: AtomicU64 = AtomicU64::new(0);

    /// Whether the check leaves `[memory, memory + len)` unread: any of it
    /// is card memory the CPU maps (`crate::titleregion`), where a read
    /// crosses the bus and would measure the bus, not the layer.
    pub(super) fn skips(memory: usize, len: usize) -> bool {
        crate::regions::meets_card_region(memory, len)
    }

    #[cfg(test)]
    thread_local! {
        /// [`SKIPPED`], by this thread alone: a test's own count, whatever
        /// the other tests of the binary skip meanwhile.
        static SKIPPED_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    #[cfg(test)]
    pub(super) fn skipped() -> u64 {
        SKIPPED_HERE.get()
    }

    #[cfg(test)]
    pub(super) fn unreadable() -> u64 {
        UNREADABLE.load(Relaxed)
    }

    /// Whether the once-a-frame sweep hashes the buffer `b` at `memory`
    /// again: a taken ring member outside the card region.
    pub(super) fn swept(memory: usize, b: &super::Buf) -> bool {
        b.taken && b.ring && !skips(memory, b.len)
    }

    /// The hash of `[memory, memory + len)` of title memory now; `None` if a
    /// page of it cannot be read, or if it is not read at all ([`skips`],
    /// counted).
    pub(super) fn read(memory: usize, len: usize) -> Option<u64> {
        if skips(memory, len) {
            SKIPPED.fetch_add(1, Relaxed);
            #[cfg(test)]
            SKIPPED_HERE.set(SKIPPED_HERE.get() + 1);
            return None;
        }
        let mut bytes = vec![0u8; len];
        if !crate::host::read_title(memory as *const u8, &mut bytes) {
            return None;
        }
        CHECK_BYTES.fetch_add(len as u64, Relaxed);
        Some(crate::bufobj::check::hash(&bytes))
    }

    /// Whether a write lock open now shares a byte with `[memory, memory + len)`.
    fn locked(memory: usize, len: usize) -> bool {
        inside(&open(), memory, memory + len, |v| v.end) > 0
    }

    /// The taken ring member at `memory` holds the bytes of its last event:
    /// hashed now.
    pub(super) fn now(memory: usize) {
        let Some((len, events)) =
            registry().get(&memory).filter(|b| b.taken && b.ring).map(|b| (b.len, b.write_locks + b.lock_uploads))
        else {
            return;
        };
        let sum = read(memory, len);
        if sum.is_none() && !skips(memory, len) {
            UNREADABLE.fetch_add(1, Relaxed);
        }
        if let Some(b) = registry().get_mut(&memory) {
            b.check = Some((events, sum));
        }
    }

    /// Once a frame (`crate::bufobj::check::sweep`): each taken ring member
    /// with no write lock open is hashed again and held against the hash of
    /// its last event. A lock or an event while hashing leaves it unjudged.
    pub(crate) fn sweep() {
        let todo: Vec<(usize, usize, u64, u64)> = registry()
            .iter()
            .filter(|&(&m, b)| swept(m, b))
            .filter_map(|(&m, b)| match b.check {
                Some((events, Some(kept))) => Some((m, b.len, events, kept)),
                _ => None,
            })
            .collect();
        for (memory, len, events, kept) in todo {
            if locked(memory, len) {
                continue;
            }
            let sum = read(memory, len);
            CHECKS.fetch_add(1, Relaxed);
            let same = registry().get(&memory).is_some_and(|b| b.write_locks + b.lock_uploads == events);
            if !same || locked(memory, len) {
                continue;
            }
            if sum.is_some_and(|sum| sum != kept) {
                changed(memory);
            }
        }
    }

    /// The taken ring member at `memory` changed with no event: counted, said
    /// once per creation chain, and hashed again.
    fn changed(memory: usize) {
        CHANGED.fetch_add(1, Relaxed);
        let Some((len, bind, chain)) = registry().get(&memory).map(|b| (b.len, b.bind, b.chain)) else { return };
        now(memory);
        static SAID: std::sync::Mutex<Vec<[u64; crate::writers::DEPTH]>> = std::sync::Mutex::new(Vec::new());
        let first = {
            let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
            let first = !said.contains(&chain);
            if first {
                said.push(chain);
            }
            first
        };
        if first {
            tracing::warn!(
                address = format_args!("{memory:#x}"),
                size = len,
                bind = format_args!("{bind:#x}"),
                created_by = crate::writers::chain_text(&chain),
                "write-combined heap: a ring member the GPU owns changed in title memory with no event of the title's \
                 (a CPU write with no lock; said once per creation chain; counted)"
            );
        }
    }

    /// The check's line for `frames` frames: the members hashed again and
    /// the bytes read in them, then since the start the members changed,
    /// the hashes not taken and the reads not made in the card region.
    pub(super) fn line(frames: f64, [checks, bytes, changed, unreadable, skipped]: [u64; 5]) -> String {
        format!(
            "  write-combined heap, taken ring members checked per frame: {:.1} hashed \
             again ({:.2} MB read for hashes in all); since the start {changed} whose title bytes changed with no event \
             (expected 0), {unreadable} hashes not taken (bytes not readable); {skipped} reads not made in the card region",
            checks as f64 / frames,
            bytes as f64 / 1e6 / frames,
        )
    }

    /// The check's line (with the taken buffers' lines).
    pub(super) fn report(frames: f64) {
        tracing::debug!(
            "{}",
            line(
                frames,
                [
                    CHECKS.swap(0, Relaxed),
                    CHECK_BYTES.swap(0, Relaxed),
                    CHANGED.load(Relaxed),
                    UNREADABLE.load(Relaxed),
                    SKIPPED.load(Relaxed),
                ]
            )
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_unlock_preserves_open_write_lock_and_finalization() {
        const BASE: usize = 0x7000_1000_0000;
        const LEN: usize = 0x1000;
        // Register a synthetic WC-heap reservation matching `regions::WC_HEAP`.
        crate::regions::reserved(BASE, LEN, 0x2000_3000, 0x283, 0x2404, false);

        let resource = Resource {
            mem_flags: 4, // owned in write-combined heap, not a texture
            bind: 0,
            memory: BASE,
            len: LEN,
        };
        let write_lock = Lock { ptr: BASE, size: 256, mode: 2, resource: Some(resource) };
        let read_lock = Lock { ptr: BASE, size: 256, mode: 1, resource: Some(resource) };

        // A standalone read lock/unlock leaves `OPEN` and `finals` untouched.
        locked(read_lock);
        assert!(!open().contains_key(&BASE));
        unlocking(read_lock);
        assert!(!open().contains_key(&BASE));
        assert!(!crate::finals::touches(BASE, BASE + 256));

        // An overlapping read lock/unlock while a write lock is open must not
        // decrement or remove the write lock's `OPEN` entry.
        locked(write_lock);
        assert_eq!(open().get(&BASE).map(|e| e.openers), Some(1));

        locked(read_lock);
        unlocking(read_lock);
        assert_eq!(open().get(&BASE).map(|e| e.openers), Some(1));
        assert!(!crate::finals::touches(BASE, BASE + 256));

        // Closing the real write lock now observes its open entry and marks the
        // written range final.
        unlocking(write_lock);
        assert!(!open().contains_key(&BASE));
        assert!(crate::finals::touches(BASE, BASE + 256));

        // Nested write locks stay balanced across an interleaved read unlock.
        locked(write_lock);
        locked(write_lock);
        assert_eq!(open().get(&BASE).map(|e| e.openers), Some(2));
        unlocking(read_lock);
        assert_eq!(open().get(&BASE).map(|e| e.openers), Some(2));
        unlocking(write_lock);
        assert_eq!(open().get(&BASE).map(|e| e.openers), Some(1));
        assert!(!crate::finals::touches(BASE, BASE + 256));
        unlocking(write_lock);
        assert!(!open().contains_key(&BASE));
        assert!(crate::finals::touches(BASE, BASE + 256));

        crate::finals::end(BASE, BASE + LEN, Ended::BufferReleased);
    }

    const NO: (bool, bool, bool) = (false, false, false);
    const RING: (bool, bool, bool) = (true, false, false);
    const TAKEN_RING: (bool, bool, bool) = (true, true, false);
    const OBJECT_RING: (bool, bool, bool) = (true, false, true);

    fn creation(bind: u16, mem_flags: u16, allocates: bool, (ring, taken_ring, object_ring): (bool, bool, bool)) -> Creating {
        Creating {
            bind,
            mem_flags,
            allocates,
            initial_data: false,
            ring,
            taken_ring,
            object_ring,
            registered: None,
            readback: false,
            decided: None,
            size: 0,
        }
    }

    /// The truth table of `registering`'s decision, by the creation alone.
    #[test]
    fn predicted_kind_by_the_creation_alone() {
        let rows: &[(u16, u16, bool, (bool, bool, bool), Kind)] = &[
            (0x88, 0, false, NO, Kind::Borrowed),          // the creation does not allocate
            (0x88, 0x980, true, NO, Kind::Texture),
            (0x88, 0x10, true, NO, Kind::ReadbackObject),  // unordered access and the readback mark
            (0x88, 0x12, true, NO, Kind::ReadbackObject),  // in a coherent heap too
            (0x80, 0, true, NO, Kind::Taken),
            (0x104, 1, true, NO, Kind::Taken),
            (0x108, 0, true, NO, Kind::Taken),
            (0x88, 0, true, TAKEN_RING, Kind::TakenRing),
            (0x88, 0, true, RING, Kind::Mirrored),         // a member of a ring whose members are not taken
            (0x108, 0x10, true, NO, Kind::Mirrored),       // a copy destination with the readback mark
            (0x88, 2, true, NO, Kind::Mirrored),           // a GPU-write bind in a coherent heap
            (0x108, 0, true, OBJECT_RING, Kind::Object),   // judged without its copy-destination bit
            (0x188, 0, true, OBJECT_RING, Kind::Mirrored), // unordered access keeps its bind: a ring member left
            (0x08, 0, true, NO, Kind::Object),
            (0x08, 3, true, NO, Kind::Object),
            (0x08, 0x10, true, NO, Kind::Mirrored),        // the readback mark, no GPU-write bind
        ];
        for &(bind, mem_flags, allocates, rings, kind) in rows {
            assert_eq!(
                predicted(&creation(bind, mem_flags, allocates, rings)),
                kind,
                "bind {bind:#x} mem_flags {mem_flags:#x} {rings:?}"
            );
        }
    }

    /// Inside the heap, with nothing taken there, `registering` makes what the
    /// prediction says. (Readback objects are left out: their registration is
    /// `crate::copyback::readbacks`' own, with tests of its own.)
    #[test]
    fn registering_agrees_with_the_prediction_inside_the_heap() {
        use crate::shadow::Registered;
        const BASE: usize = 0x7000_2000_0000;
        crate::regions::reserved(BASE, 1 << 24, 0x2000_3000, 0x283, 0x2404, false);
        // rings: 0 none, 1 a ring, 2 a ring whose members are taken, 3 a ring whose members are objects
        let rows: [(u16, u16, u8); 7] =
            [(0x80, 0, 0), (0x104, 1, 0), (0x88, 0, 2), (0x88, 0, 1), (0x108, 0x10, 0), (0x08, 0, 0), (0x108, 0, 3)];
        for (i, (bind, mem_flags, rings)) in rows.into_iter().enumerate() {
            if rings > 0 {
                ring_filling(true);
            }
            taken_rings_making(rings == 2);
            object_rings_making(rings == 3);
            creating(bind, mem_flags, true, false);
            let kind = predicted(&CREATING.with(Cell::get).expect("a creation under way"));
            let made = match registering(BASE + i * 0x10_0000, 0x1000) {
                Registered::Taken(_) if rings > 0 => Kind::TakenRing,
                Registered::Taken(_) => Kind::Taken,
                Registered::Uploaded(_) => Kind::Object,
                Registered::Mirrored => Kind::Mirrored,
            };
            create_ended(false);
            taken_rings_making(false);
            object_rings_making(false);
            ring_filling(false);
            assert_eq!(made, kind, "bind {bind:#x} mem_flags {mem_flags:#x} rings {rings}");
        }
    }

    /// What was registered for a creation, as a kind: the readback object first, then a taken ring member
    /// before any other taken buffer, then the object the class decided, a texture, and the rest mirrored.
    #[test]
    fn made_kind_by_what_was_registered() {
        use crate::bufobj::{Heap, Out};
        type Row = (u16, bool, Option<(usize, usize, bool)>, bool, Option<Result<Heap, Out>>, Kind);
        let taken = Some((0x1000, 0x100, true));
        let plain = Some((0x1000, 0x100, false));
        let rows: &[Row] = &[
            // mem_flags, ring, registered, readback, decided
            (0x10, false, taken, true, None, Kind::ReadbackObject),
            (0x10, true, taken, true, None, Kind::ReadbackObject), // a readback object made inside a ring's fill
            (0, true, taken, false, Some(Err(Out::GpuWrite)), Kind::TakenRing),
            (0, false, taken, false, Some(Err(Out::GpuWrite)), Kind::Taken),
            (0, false, plain, false, Some(Ok(Heap::WcHeap)), Kind::Object),
            (0, false, None, false, Some(Ok(Heap::WcHeap)), Kind::Object), // decided at the return, no resource
            (0, true, plain, false, Some(Ok(Heap::WcHeap)), Kind::Object), // a ring member in the class
            (0x980, false, plain, false, None, Kind::Texture),
            (0x980, false, None, false, None, Kind::Texture),
            (0, false, plain, false, Some(Err(Out::Readback)), Kind::Mirrored),
            (0, true, plain, false, None, Kind::Mirrored), // a ring member registered, not taken
            (0, false, None, false, None, Kind::Mirrored),
        ];
        for &(mem_flags, ring, registered, readback, decided, kind) in rows {
            let c = Creating { registered, readback, decided, ..creation(0x88, mem_flags, true, (ring, false, false)) };
            assert_eq!(made(&c), kind, "mem_flags {mem_flags:#x} ring {ring} {registered:?} readback {readback} {decided:?}");
        }
    }

    /// What the census is told at a creation's end: nothing for one that failed or allocated nothing; else
    /// the predicted kind, the kind made, the bytes noted at the allocation and whether a resource was registered.
    #[test]
    fn census_of_a_creation_that_ended() {
        let ring = Creating {
            registered: Some((0x1000, 0x3000, true)),
            decided: Some(Err(crate::bufobj::Out::GpuWrite)),
            size: 0x3000,
            ..creation(0x88, 0, true, TAKEN_RING)
        };
        assert_eq!(census_of(true, &ring), Some((Kind::TakenRing, Kind::TakenRing, 0x3000, true)));
        assert_eq!(census_of(false, &ring), None, "a creation that failed");
        // Predicted a taken ring member, with no resource registered: not agreed, and said so.
        let unregistered = Creating { size: 0x2000, ..creation(0x88, 0, true, TAKEN_RING) };
        assert_eq!(census_of(true, &unregistered), Some((Kind::TakenRing, Kind::Mirrored, 0x2000, false)));
        // Registered as another kind than predicted (a range there was taken already).
        let other = Creating { registered: Some((0x1000, 0x100, false)), size: 0x100, ..creation(0x80, 0, true, NO) };
        assert_eq!(census_of(true, &other), Some((Kind::Taken, Kind::Mirrored, 0x100, true)));
        // On memory the caller gave: nothing allocated, nothing told (its kind made would never agree).
        let borrowed = Creating { registered: Some((0x1000, 0x100, false)), ..creation(0x08, 0, false, NO) };
        assert_eq!(census_of(true, &borrowed), None);
    }

    #[test]
    fn allocating_notes_the_size_on_the_creation_under_way() {
        let _on = crate::censuson::forced::hold(true);
        create_ended(false);
        assert_eq!(allocating(0x3000), None, "no creation under way");
        creating(0x80, 0, true, false);
        assert_eq!(allocating(0x3000), Some(Kind::Taken));
        assert_eq!(CREATING.with(Cell::get).map(|c| c.size), Some(0x3000));
        create_ended(false);
    }

    /// With the census off the allocation's size is not noted; the predicted kind is given all the same.
    #[test]
    fn allocating_notes_nothing_with_the_census_off() {
        let _off = crate::censuson::forced::hold(false);
        create_ended(false);
        creating(0x80, 0, true, false);
        assert_eq!(allocating(0x3000), Some(Kind::Taken));
        assert_eq!(CREATING.with(Cell::get).map(|c| c.size), Some(0));
        create_ended(false);
    }

    /// The releases the census follows: memory of the heap's kinds (cpu_kind 0 or 1), as [`released`] tests.
    #[test]
    fn releases_followed_are_those_of_the_heap_s_kinds_with_memory() {
        assert!(release_followed(0x1000, 0));
        assert!(release_followed(0x1000, 1));
        assert!(!release_followed(0x1000, 2));
        assert!(!release_followed(0x1000, 3));
        assert!(!release_followed(0, 0));
        assert!(!release_followed(0, 1));
    }

    /// The two wrappers the title's hooks run their originals in: the original's value comes back as it
    /// was, the frees made while the release's original runs are that release's, and the free's own value
    /// is what the census keeps.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn release_path_wrappers_pass_the_originals_values_and_follow_the_frees() {
        use crate::titlecensus::forced;
        const BASE: usize = 0x7000_6000_0000;
        crate::regions::reserved(BASE, 0x1_0000, 0x2000_3000, 0x283, 0x2404, false);
        let _on = forced::hold(true);
        // cpu_kind 1: followed. The free inside leaves 0x11 in `rax`, the release returns 0x77.
        let returned = parts_release_followed(BASE, 1, || {
            assert_eq!(heap_free_followed(BASE, || 0x11), 0x11);
            0x77u64
        });
        assert_eq!(returned, 0x77);
        // cpu_kind 2: not followed, though its memory is freed inside.
        assert_eq!(parts_release_followed(BASE + 0x1000, 2, || heap_free_followed(BASE + 0x1000, || 0x22)), 0x22);
        // A free before its release began and one after it returned are not the release's.
        heap_free_followed(BASE + 0x2000, || 0x33);
        parts_release_followed(BASE + 0x2000, 0, || 0u64);
        heap_free_followed(BASE + 0x2000, || 0x33);
        let path = forced::seen().2;
        assert_eq!((path.releases, path.one, path.none, path.many, path.apart), (2, 1, 1, 0, 1));
        assert_eq!(path.matching.kept, vec![(0x11, 1)]);
        assert_eq!(path.left.kept, vec![(0x11, 1), (0x22, 1), (0x33, 2)]);
        assert_eq!(path.frees_outside, 3);
    }

    /// A taken ring member and another taken buffer, from creation to release, through the functions the
    /// title's hooks call: the census gets each creation with its bytes and agreement, each write lock by
    /// ring membership, and each lock-close upload by ring membership.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_census_follows_taken_buffers_from_creation_to_release() {
        use crate::shadow::Registered;
        use crate::titlecensus::{forced, K};
        // Real memory, so the diagnostics' hash of a ring member's bytes reads it.
        let heap: &'static mut [u8] = Box::leak(vec![0u8; 0x4_0000].into_boxed_slice());
        let base = (heap.as_ptr() as usize + 0xFFFF) & !0xFFFF;
        let (member, other) = (base, base + 0x1_0000);
        crate::regions::reserved(base, 0x2_0000, 0x2000_3000, 0x283, 0x2404, false);
        let _on = forced::hold(true);
        // The ring member: 0x3000 bytes allocated, 0x2000 registered.
        ring_filling(true);
        taken_rings_making(true);
        creating(0x88, 0, true, false);
        assert_eq!(allocating(0x3000), Some(Kind::TakenRing));
        assert!(matches!(registering(member, 0x2000), Registered::Taken(_)));
        create_ended(true);
        taken_rings_making(false);
        ring_filling(false);
        // Another taken buffer, no ring member.
        creating(0x80, 0, true, false);
        assert_eq!(allocating(0x1000), Some(Kind::Taken));
        assert!(matches!(registering(other, 0x1000), Registered::Taken(_)));
        create_ended(true);
        // A creation predicted taken for which nothing is registered.
        creating(0x80, 0, true, false);
        assert_eq!(allocating(0x500), Some(Kind::Taken));
        create_ended(true);
        let buf = |len: usize, ring: bool| Buf {
            len,
            bind: 0x88,
            initial_data: false,
            write_locks: 0,
            taken: true,
            lock_uploads: 0,
            ring,
            chain: [0; crate::writers::DEPTH],
            check: None,
        };
        registry().insert(member, buf(0x2000, true));
        registry().insert(other, buf(0x1000, false));
        let resource = |memory: usize, len: usize| Resource { mem_flags: 4, bind: 0x88, memory, len };
        let write = |memory: usize, len: usize| Lock { ptr: memory, size: len, mode: 2, resource: Some(resource(memory, len)) };
        // Two write locks on the member, one on the other buffer.
        for _ in 0..2 {
            locked(write(member, 0x2000));
            unlocking(write(member, 0x2000));
        }
        locked(write(other, 0x1000));
        unlocking(write(other, 0x1000));
        let (counts, more, _) = forced::seen();
        let n = |k: K| counts[k as usize];
        assert_eq!(more.created[Kind::TakenRing as usize], [1, 0x3000, 1]);
        assert_eq!(more.created[Kind::Taken as usize], [2, 0x1500, 1]);
        assert_eq!(more.not_agreed[Kind::Taken as usize], [1, 0]);
        assert_eq!((n(K::TakenLocksRing), n(K::TakenLocksOther)), (2, 1));
        assert_eq!((n(K::TakenCloseRing), n(K::TakenCloseRingBytes)), (2, 0x4000));
        assert_eq!((n(K::TakenCloseOther), n(K::TakenCloseOtherBytes)), (1, 0x1000));
        released(member, 0);
        released(other, 1);
        assert!(!crate::regions::touches_taken(base, 0x2_0000));
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_check_does_not_read_the_card_region() {
        const CARD: usize = 0x7001_5000_0000;
        crate::regions::card_region(CARD, 1 << 20);
        assert!(check::skips(CARD, 4096));
        assert!(!check::skips(0x7000_1000_0000, 4096));
        // A read that only partly lies in the region is not made either.
        assert!(check::skips(CARD - 4096, 8192) && check::skips(CARD + (1 << 20) - 4096, 8192));
        assert!(!check::skips(CARD - 4096, 4096) && !check::skips(CARD + (1 << 20), 4096));
        // No read is asked for: nothing is hashed, and the read is counted as not made.
        let skipped = check::skipped();
        assert_eq!(check::read(CARD, 4096), None);
        assert_eq!(check::skipped(), skipped + 1);
        // A ring member there. Its events leave it unread, and that is not "bytes not readable".
        let member = CARD + 0x1_0000;
        let buf = |check| Buf {
            len: 0x2000,
            bind: 0x88,
            initial_data: false,
            write_locks: 0,
            taken: true,
            lock_uploads: 0,
            ring: true,
            chain: [0; crate::writers::DEPTH],
            check,
        };
        registry().insert(member, buf(None));
        let unreadable = check::unreadable();
        check::now(member);
        assert_eq!(check::unreadable(), unreadable, "a read not made is not a read that failed");
        assert_eq!(check::skipped(), skipped + 2);
        assert_eq!(registry().get(&member).and_then(|b| b.check), Some((0, None)));
        // The sweep passes it by, whatever hash it is held against.
        assert!(!check::swept(member, &buf(Some((0, Some(7))))));
        assert!(check::swept(0x7000_1000_0000, &buf(None)), "a member of the title's heap is swept as before");
        assert!(!check::swept(0x7000_1000_0000, &Buf { ring: false, ..buf(None) }), "ring members only");
        registry().get_mut(&member).expect("the member").check = Some((0, Some(7)));
        let checks = check::skipped();
        check::sweep();
        assert_eq!(check::skipped(), checks, "the sweep asks no read of it");
        registry().remove(&member);
    }

    /// The check's line: each figure in its place, the reads not made in the card region last.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_checks_line_gives_the_reads_not_made_in_the_card_region() {
        assert_eq!(
            check::line(2.0, [4, 1_000_000, 3, 6, 5]),
            "  write-combined heap, taken ring members checked per frame: 2.0 hashed again (0.50 MB read for hashes in \
             all); since the start 3 whose title bytes changed with no event (expected 0), 6 hashes not taken (bytes not \
             readable); 5 reads not made in the card region"
        );
        // The report says it with the check's own counters, in that order (however the call is laid out).
        let source: String = include_str!("wcheap.rs").split_whitespace().collect();
        let said = "line(frames,[CHECKS.swap(0,Relaxed),CHECK_BYTES.swap(0,Relaxed),CHANGED.load(Relaxed),\
                    UNREADABLE.load(Relaxed),SKIPPED.load(Relaxed)";
        assert_eq!(source.matches(said).count(), 1);
    }

    /// A write lock's close on a taken buffer in a card region is not counted as bytes sent up: its
    /// copy is the title's own bytes. It is counted apart.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_census_counts_a_close_in_the_card_region_apart() {
        use crate::titlecensus::{forced, K};
        const HEAP: usize = 0x7001_a000_0000;
        const CARD: usize = 0x7001_b000_0000;
        crate::regions::reserved(HEAP, 0x1_0000, 0x2000_3000, 0x283, 0x2404, false);
        crate::regions::card_region(CARD, 0x1_0000);
        let _on = forced::hold(true);
        let buf = |ring: bool| Buf {
            len: 0x2000,
            bind: 0x88,
            initial_data: false,
            write_locks: 0,
            taken: true,
            lock_uploads: 0,
            ring,
            chain: [0; crate::writers::DEPTH],
            check: None,
        };
        let resource = |memory: usize| Resource { mem_flags: 4, bind: 0x88, memory, len: 0x2000 };
        let write = |memory: usize| Lock { ptr: memory, size: 0x2000, mode: 2, resource: Some(resource(memory)) };
        let _ = forced::seen();
        // (The one in the title's heap is no ring member: nothing is mapped there for the check to hash.)
        for (memory, ring) in [(HEAP, false), (CARD, true)] {
            assert!(crate::regions::take(memory, 0x2000));
            registry().insert(memory, buf(ring));
            locked(write(memory));
            unlocking(write(memory));
            registry().remove(&memory);
            assert!(crate::regions::untake(memory));
        }
        let (counts, ..) = forced::seen();
        let n = |k: K| counts[k as usize];
        assert_eq!((n(K::TakenLocksRing), n(K::TakenLocksOther)), (1, 1), "both write locks are counted");
        assert_eq!((n(K::TakenCloseOther), n(K::TakenCloseOtherBytes)), (1, 0x2000), "sent up: the title's heap only");
        assert_eq!((n(K::TakenCloseRing), n(K::TakenCloseRingBytes)), (0, 0), "the ring member is in the card region");
        assert_eq!((n(K::TakenCloseRegion), n(K::TakenCloseRegionBytes)), (1, 0x2000), "not sent: in the card region");
    }
}
