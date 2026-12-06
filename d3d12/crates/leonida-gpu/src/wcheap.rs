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
//! Not here, and listed in `docs/event-memory-gaps.md`: the buffers the GPU owns, the readback objects, the final
//! ranges of the heap (`crate::finals`), the object that the layer's registration of the API's resource would
//! make inside the creation.

use std::cell::Cell;

/// What the title's creation of a buffer under way on this thread says ([`creating`]).
#[derive(Clone, Copy)]
struct Creating {
    bind: u16,
    mem_flags: u16,
    /// Inside the creation of rings whose members are buffer objects ([`object_rings_making`]).
    object_ring: bool,
    /// The class's rule for it, once its memory is known (the heap, or why it is left out).
    decided: Option<Result<crate::event_bufobj::Heap, crate::event_bufobj::Out>>,
}

thread_local! {
    static CREATING: Cell<Option<Creating>> = const { Cell::new(None) };
    /// The title's ring fill calls open on this thread.
    static RING_DEPTH: Cell<u32> = const { Cell::new(0) };
    /// Calls open on this thread of the functions that make the rings whose members are buffer objects.
    static OBJECT_RING_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// The title's ring fill begins (`entering`) or ends on this thread: the buffers made between are ring members.
pub fn ring_filling(entering: bool) {
    RING_DEPTH.with(|d| d.set(if entering { d.get() + 1 } else { d.get().saturating_sub(1) }));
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
pub fn creating(bind: u16, mem_flags: u16, _allocates: bool, _initial_data: bool) {
    let ring = RING_DEPTH.with(Cell::get) > 0;
    let object_ring = ring && OBJECT_RING_DEPTH.with(Cell::get) > 0;
    CREATING.with(|c| c.set(Some(Creating { bind, mem_flags, object_ring, decided: None })));
}

/// The title's creation returned (`ok`: it succeeded) on this thread: what the class's rule left a candidate out
/// for is counted.
pub fn create_ended(ok: bool) {
    let Some(c) = CREATING.with(Cell::take) else { return };
    if ok && let Some(Err(why)) = c.decided {
        crate::event_bufobj::left_out(why);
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

/// The title's creation returned true for `resource`, having allocated its memory: the object of
/// `crate::event_bufobj`'s class, if the rule holds, goes into the registry, and objects still registered over its memory
/// whose release was not seen are let go.
pub fn created(resource: Resource, _initial_data: bool) {
    if !crate::event_memory::on() || resource.memory == 0 || resource.len == 0 {
        return;
    }
    let Some(mut c) = CREATING.with(Cell::get) else { return };
    let object = if resource.texture() {
        None
    } else {
        let decided = crate::event_bufobj::decide(class_bind(&c), c.mem_flags, resource.memory, resource.len);
        c.decided = Some(decided);
        CREATING.with(|cell| cell.set(Some(c)));
        decided.ok().map(|heap| crate::event_bufobj::Object::new(resource.memory, resource.len, c.bind, c.mem_flags, heap, false))
    };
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
    let decided = crate::event_bufobj::decide(class_bind(&c), c.mem_flags, start, len).and_then(|heap| {
        if crate::shadow::meets_registered(start, len) || crate::event_bufobj::meets(start, len) { Err(Out::Over) } else { Ok(heap) }
    });
    let object = decided.ok().map(|heap| crate::event_bufobj::Object::new(start, len, c.bind, c.mem_flags, heap, true));
    let decided = match &object {
        Some(object) if crate::event_bufobj::created_borrowed(object) => decided,
        Some(_) => Err(Out::Over),
        None => decided,
    };
    if let Err(why) = decided {
        crate::event_bufobj::borrowed_out(why);
    }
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
}

/// The buffer memory at `memory` (cpu_kind `cpu_kind`) is about to go back to its heap: the object of
/// `crate::event_bufobj` there (either heap, in the class or not) goes, however it was registered.
pub fn released(memory: usize, _cpu_kind: u8) {
    if memory == 0 || !crate::event_memory::on() {
        return;
    }
    if let Some(object) = crate::event_bufobj::released(memory) {
        crate::objfeed::let_go(&object);
    }
}

/// The buffer object of the class that `lock` is on: the object at the lock's resource's memory, else the one
/// holding its pointer.
fn lock_object(lock: &Lock) -> Option<std::sync::Arc<crate::event_bufobj::Object>> {
    let object = lock.resource.and_then(|resource| crate::event_bufobj::at(resource.memory)).or_else(|| crate::event_bufobj::holding(lock.ptr))?;
    object.in_class().then_some(object)
}

/// The title's lock returned true for `lock`: on a buffer object, a read lock takes it out of the class (the CPU
/// reads GPU output there) and any other lock is noted open on it.
pub fn locked(lock: Lock) {
    if lock.ptr == 0 || lock.size == 0 || !crate::event_memory::on() {
        return;
    }
    if let Some(object) = lock_object(&lock) {
        if lock.mode == 1 {
            object.leave(crate::event_bufobj::Leave::ReadLock);
        } else {
            crate::event_bufobj::lock_opened(&object);
        }
    }
}

/// The title's unlock is about to run for `lock`, the end of a write window: on a buffer object the whole object
/// goes up from title memory, whether the lock's opening was seen or not; before its first use nothing does.
pub fn unlocking(lock: Lock) {
    if lock.ptr == 0 || lock.size == 0 || !crate::event_memory::on() {
        return;
    }
    if lock.mode != 1
        && let Some(object) = lock_object(&lock)
    {
        crate::event_bufobj::lock_closing(&object);
        let (how, bytes) = crate::objfeed::written(&object);
        crate::event_bufobj::closed(how, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_bind_drops_the_copy_destination_bit_inside_an_object_ring() {
        let mut c = Creating { bind: 0x108, mem_flags: 4, object_ring: true, decided: None };
        assert_eq!(class_bind(&c), 0x8);
        c.bind = 0x88;
        assert_eq!(class_bind(&c), 0x88);
        c.object_ring = false;
        c.bind = 0x108;
        assert_eq!(class_bind(&c), 0x108);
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
