//! Buffer objects of the write-combined and coherent heaps that the CPU writes and the GPU only reads
//! ("uploaded"), kept apart from the page watching (`LEONIDA_EVENT_MEMORY`).
//!
//! **The class**, decided where the title creates a buffer (`crate::wcheap`): the creation allocated the object's
//! memory, all of it lies in the write-combined heap or in a reservation labelled GPU coherent
//! (`crate::regions`), it has no GPU-write bind (0x80, 0x104, 0x108; a member of a ring made inside
//! `crate::wcheap::object_rings_making`'s functions is judged without its copy-destination bit) and no "the CPU
//! reads this" mark (bit 2 of the GPU's kind). Whether the API makes a resource for it does not enter. A creation
//! on borrowed memory (its memory field set by the caller) starting in one of the two heaps is a candidate by the
//! same rule and one more: no registered buffer or object holds a byte of it (an alias over a live owner);
//! registered at the return, its release is seen at the buffer's own release, which names it.
//!
//! **What is done with it.** The object is registered once, at the return of the title's creation. Its card
//! side is made at its first use (`crate::objfeed`, placed by `crate::port::place_for`), and title memory's bytes
//! go up to it ahead of the next submission; the whole object goes up again at each close of a write lock on it,
//! seen opened or not. Nothing asks the write watch, refreshes, snapshots, compares or writes back for it. Its
//! range is not the GPU's: title memory stays the truth, for the title and for the layer's own readers of it.
//!
//! **Leaving the class** ([`Leave`]): a read lock on it, shader writes a list declares on its copy, a copy of the
//! title's into it, a write of the layer's into its title memory. The object is mirrored from then on: its card
//! side is let go and the next ask for its copy makes one the way it did before (`crate::shadow`).
//!
//! **Counts** ([`line`]): objects made and released, the bytes that went up, objects that left by reason. In
//! diagnostics builds `report` adds the miss count (asks in the two heaps that find no registered object, by who
//! asked and what the address is), every creation seen in the two heaps (`seen`) and the open-lock watch of the two
//! rings locked across the render frame (`rings`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, RwLock};

/// Every creation seen in the two heaps and the misses named by them.
#[cfg(feature = "diagnostics")]
pub(crate) mod seen;
/// The open-lock diagnostic of the two rings locked across the render frame.
#[cfg(feature = "diagnostics")]
pub(crate) mod rings;

/// The heap an object of the class lies in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub(crate) enum Heap {
    WcHeap = 0,
    Coherent = 1,
}

/// Why a candidate (a creation that allocated its memory, or one on borrowed memory in the two heaps) is not in
/// the class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub(crate) enum Out {
    /// A GPU-write bind (0x80, 0x104, 0x108).
    GpuWrite = 0,
    /// Marked "the CPU reads this" (a readback ring).
    Readback = 1,
    /// Memory outside the two heaps, or partly outside.
    Elsewhere = 2,
    /// Borrowed memory another registered buffer or object holds (an alias: the bytes are that one's, its events
    /// say when they change).
    Over = 3,
    /// Borrowed memory the API made a resource for inside the creation (registered as a mirrored buffer, as
    /// before).
    Api = 4,
    /// A readback object (`crate::copyback::readbacks`): the readback mark and a GPU-write bind, the GPU's from its
    /// creation.
    ReadbackObject = 5,
}

const OUTS: usize = 6;

#[cfg(feature = "diagnostics")]
const OUT_WORDS: [&str; OUTS] = [
    "a GPU-write bind",
    "the readback mark",
    "memory partly outside the two heaps",
    "over memory another registered buffer holds",
    "an API resource made for it",
    "a readback object (the GPU's, copied back behind its writers)",
];

/// Why an object left the class.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub(crate) enum Leave {
    /// A read lock on it (the CPU reads GPU output there).
    ReadLock = 1,
    /// A list declares shader writes to its copy.
    ShaderWrites = 2,
    /// A copy of the title's (buffer copy, read back) names it as the destination, or a bottom-of-pipe write lands
    /// in it.
    CopyDest = 3,
    /// A write of the layer's into its title memory (a copy-back of a mirrored copy over it, a title copy done in
    /// title memory).
    LayerWrite = 4,
}

const LEAVES: usize = 4;
const LEAVE_WORDS: [&str; LEAVES] = ["a read lock", "shader writes declared", "a copy's destination", "a write of the layer's"];

/// A buffer object of the class (or one that left it).
pub(crate) struct Object {
    pub(crate) start: usize,
    pub(crate) len: usize,
    bind: u16,
    mem_flags: u16,
    heap: Heap,
    /// 0 while in the class, else the [`Leave`] it left by.
    left: AtomicU8,
    /// Write locks open on it now.
    open: AtomicU32,
    /// Its memory is the caller's (the creation's memory field), not allocated by the creation: its release is
    /// seen at the buffer's own release, which names it, not at the release of the memory.
    borrowed: bool,
    /// The title's frames above the creation.
    #[cfg(feature = "diagnostics")]
    chain: [u64; crate::writers::DEPTH],
}

impl Object {
    /// A new object over `[start, start + len)` of `heap`, with the creator's bind and mem_flags; `borrowed`: its
    /// memory is the caller's.
    pub(crate) fn new(start: usize, len: usize, bind: u16, mem_flags: u16, heap: Heap, borrowed: bool) -> Arc<Object> {
        Arc::new(Object {
            start,
            len,
            bind,
            mem_flags,
            heap,
            left: AtomicU8::new(0),
            open: AtomicU32::new(0),
            borrowed,
            #[cfg(feature = "diagnostics")]
            chain: crate::writers::title_chain(),
        })
    }

    /// Whether a write lock on it is open now.
    pub(crate) fn lock_open(&self) -> bool {
        self.open.load(Relaxed) != 0
    }

    /// Whether it is in the class still.
    pub(crate) fn in_class(&self) -> bool {
        self.left.load(Relaxed) == 0
    }

    /// Its state for the writer log: in the class, or the reason it left.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn left_words(&self) -> Option<&'static str> {
        let left = self.left.load(Relaxed);
        (left != 0).then(|| LEAVE_WORDS[left as usize - 1])
    }

    /// It leaves the class for `why` (the first reason only): counted, said once per reason, and its card side
    /// and the copies placed over it are let go, so that the next ask makes the mirrored copy of before.
    pub(crate) fn leave(self: &Arc<Self>, why: Leave) {
        if self.left.compare_exchange(0, why as u8, Relaxed, Relaxed).is_err() {
            return;
        }
        add(LEFT + why as usize - 1, 1);
        crate::objfeed::let_go(self);
        static SAID: std::sync::Mutex<[bool; LEAVES]> = std::sync::Mutex::new([false; LEAVES]);
        let first = !std::mem::replace(&mut SAID.lock().unwrap_or_else(|e| e.into_inner())[why as usize - 1], true);
        if first {
            tracing::info!(
                address = format_args!("{:#x}", self.start),
                size = self.len,
                bind = format_args!("{:#x}", self.bind),
                mem_flags = format_args!("{:#x}", self.mem_flags),
                heap = ?self.heap,
                "buffer objects: an object left the class ({}), mirrored from now on (said once per reason; counted)",
                LEAVE_WORDS[why as usize - 1]
            );
        }
    }
}

/// The objects by start; they do not overlap.
static OBJECTS: RwLock<BTreeMap<usize, Arc<Object>>> = RwLock::new(BTreeMap::new());
/// Whether any object was registered (asked first by the hot paths).
static ANY: AtomicBool = AtomicBool::new(false);

fn objects() -> std::sync::RwLockReadGuard<'static, BTreeMap<usize, Arc<Object>>> {
    OBJECTS.read().unwrap_or_else(|e| e.into_inner())
}

fn objects_mut() -> std::sync::RwLockWriteGuard<'static, BTreeMap<usize, Arc<Object>>> {
    OBJECTS.write().unwrap_or_else(|e| e.into_inner())
}

/// Whether any object was registered.
#[inline]
pub(crate) fn any() -> bool {
    ANY.load(Relaxed)
}

/// The objects of `map` sharing a byte with `[at, end)`.
fn meeting(map: &BTreeMap<usize, Arc<Object>>, at: usize, end: usize) -> impl Iterator<Item = &Arc<Object>> {
    map.range(..end).rev().take_while(move |(_, o)| o.start + o.len > at).map(|(_, o)| o)
}

/// The class's rule for a creation that allocated `[start, start + len)` with these bind flags and mem_flags: the
/// heap it lies in, or why it is left out.
pub(crate) fn decide(bind: u16, mem_flags: u16, start: usize, len: usize) -> Result<Heap, Out> {
    if bind & 0x80 != 0 || bind == 0x104 || bind == 0x108 {
        return Err(Out::GpuWrite);
    }
    if (mem_flags >> 3) & 2 != 0 {
        return Err(Out::Readback);
    }
    if crate::regions::in_wc_heap(start, len) {
        Ok(Heap::WcHeap)
    } else if crate::regions::in_coherent(start, len) {
        Ok(Heap::Coherent)
    } else {
        Err(Out::Elsewhere)
    }
}

/// A candidate of the class was left out for `why` (counted).
pub(crate) fn left_out(why: Out) {
    add(OUT + why as usize, 1);
}

/// The title's creation of `object` returned true: it is in the registry from now on, in place of any other
/// object over its bytes (one whose release was not seen: counted, must be 0), which are returned for the caller
/// to let their card sides go.
pub(crate) fn created(object: &Arc<Object>) -> Vec<Arc<Object>> {
    let stale: Vec<Arc<Object>> = {
        let mut map = objects_mut();
        let over: Vec<usize> = meeting(&map, object.start, object.start + object.len)
            .filter(|o| !Arc::ptr_eq(o, object))
            .map(|o| o.start)
            .collect();
        let stale: Vec<Arc<Object>> = over.into_iter().filter_map(|s| map.remove(&s)).collect();
        map.insert(object.start, object.clone());
        ANY.store(true, Relaxed);
        stale
    };
    add(CREATED + object.heap as usize, 1);
    add(CREATED_BYTES + object.heap as usize, object.len as u64);
    add(STALE, stale.len() as u64);
    stale
}

/// Another creation that allocated `[start, start + len)` and is not of the class: objects still registered over
/// it (releases not seen) are taken out (counted with [`created`]'s) and returned.
pub(crate) fn allocated_over(start: usize, len: usize) -> Vec<Arc<Object>> {
    if !ANY.load(Relaxed) || len == 0 {
        return Vec::new();
    }
    let mut map = objects_mut();
    let over: Vec<usize> = meeting(&map, start, start + len).map(|o| o.start).collect();
    let stale: Vec<Arc<Object>> = over.into_iter().filter_map(|s| map.remove(&s)).collect();
    add(STALE, stale.len() as u64);
    stale
}

/// Whether a registered object, in the class or not, shares a byte with `[start, start + len)`.
pub(crate) fn meets(start: usize, len: usize) -> bool {
    ANY.load(Relaxed) && meeting(&objects(), start, start.saturating_add(len.max(1))).next().is_some()
}

/// The title's creation of `object` on borrowed memory returned true: it is in the registry from now on, unless
/// another object holds a byte of its memory (false: nothing is let go, the memory has a live owner).
pub(crate) fn created_borrowed(object: &Arc<Object>) -> bool {
    {
        let mut map = objects_mut();
        if meeting(&map, object.start, object.start + object.len).next().is_some() {
            return false;
        }
        map.insert(object.start, object.clone());
        ANY.store(true, Relaxed);
    }
    add(BORROWED_IN + object.heap as usize, 1);
    add(BORROWED_IN_BYTES + object.heap as usize, object.len as u64);
    true
}

/// A creation on borrowed memory in the two heaps was left out for `why` (counted).
pub(crate) fn borrowed_out(why: Out) {
    add(BORROWED_OUT + why as usize, 1);
}

/// The release of the object at `start` (the memory the buffer owned goes back to its heap): out of the registry
/// (returned). An object on borrowed memory there stays (its own release is [`released_borrowed`]).
pub(crate) fn released(start: usize) -> Option<Arc<Object>> {
    if !ANY.load(Relaxed) {
        return None;
    }
    let mut map = objects_mut();
    if map.get(&start).is_none_or(|o| o.borrowed) {
        return None;
    }
    let gone = map.remove(&start)?;
    drop(map);
    add(RELEASED, 1);
    Some(gone)
}

/// The release of a buffer on borrowed memory at `start`: the object on borrowed memory there, if any, out of the
/// registry (returned).
pub(crate) fn released_borrowed(start: usize) -> Option<Arc<Object>> {
    if !ANY.load(Relaxed) {
        return None;
    }
    let mut map = objects_mut();
    if !map.get(&start).is_some_and(|o| o.borrowed) {
        return None;
    }
    let gone = map.remove(&start)?;
    drop(map);
    add(BORROWED_RELEASED, 1);
    Some(gone)
}

/// The object at `start`, in the class or not.
pub(crate) fn at(start: usize) -> Option<Arc<Object>> {
    if !ANY.load(Relaxed) {
        return None;
    }
    objects().get(&start).cloned()
}

/// The object holding `address`, in the class or not.
pub(crate) fn holding(address: usize) -> Option<Arc<Object>> {
    if !ANY.load(Relaxed) {
        return None;
    }
    let map = objects();
    map.range(..=address).next_back().map(|(_, o)| o).filter(|o| address < o.start + o.len).cloned()
}

/// [`holding`] for the write-fault handler: if another thread holds the
/// object table, this says none rather than waiting in the handler.
#[cfg(feature = "diagnostics")]
pub(crate) fn holding_at_fault(address: usize) -> Option<Arc<Object>> {
    if !ANY.load(Relaxed) {
        return None;
    }
    let map = OBJECTS.try_read().ok()?;
    map.range(..=address).next_back().map(|(_, o)| o).filter(|o| address < o.start + o.len).cloned()
}

/// The object of the class that holds all of `[at, at + len)`, if there is one.
pub(crate) fn class_holding(at: usize, len: usize) -> Option<Arc<Object>> {
    holding(at).filter(|o| o.in_class() && at.saturating_add(len.max(1)) <= o.start + o.len)
}

/// The objects of the class sharing a byte with `[at, at + len)` leave it for `why`.
pub(crate) fn leave_over(at: usize, len: usize, why: Leave) {
    if !ANY.load(Relaxed) || len == 0 {
        return;
    }
    let hit: Vec<Arc<Object>> = meeting(&objects(), at, at.saturating_add(len)).filter(|o| o.in_class()).cloned().collect();
    for o in hit {
        o.leave(why);
    }
}

/// The layer is about to write title memory `[at, at + len)` (a copy-back, a title copy carried out in title
/// memory): the objects of the class there leave it.
#[inline]
pub(crate) fn layer_writes(at: usize, len: usize) {
    if ANY.load(Relaxed) {
        leave_over(at, len, Leave::LayerWrite);
    }
}

/// A list of the title's declares shader writes to `[at, at + len)`: the objects of the class there leave it.
#[inline]
pub(crate) fn shader_writes(at: usize, len: usize) {
    if ANY.load(Relaxed) {
        leave_over(at, len, Leave::ShaderWrites);
    }
}

/// A list of the title's names `[at, at + len)` as a copy's destination: the objects of the class there leave it
/// before the copy is recorded.
#[inline]
pub(crate) fn destination(at: usize, len: usize) {
    if ANY.load(Relaxed) {
        leave_over(at, len, Leave::CopyDest);
    }
}

/// A write lock (any mode but read) was opened on `object`.
pub(crate) fn lock_opened(object: &Object) {
    object.open.fetch_add(1, Relaxed);
    add(LOCKS, 1);
}

/// A write lock on `object` closes: whether one was seen open.
pub(crate) fn lock_closing(object: &Object) -> bool {
    let seen = object.open.fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_ok();
    if !seen {
        add(CLOSES_UNSEEN, 1);
    }
    seen
}

/// What a close of a write lock did with the object's bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Closed {
    /// They went up to its card side.
    Sent,
    /// No card side yet: its first use reads title memory.
    BeforeUse,
}

/// A close of a write lock on an object was handled; `bytes` went up (`Closed::Sent`).
pub(crate) fn closed(how: Closed, bytes: usize) {
    match how {
        Closed::Sent => {
            add(CLOSES, 1);
            add(CLOSE_BYTES, bytes as u64);
        }
        Closed::BeforeUse => add(CLOSES_BEFORE_USE, 1),
    }
}

/// An object's bytes went up at the submission of a list that used it under an open write lock (counted).
pub(crate) fn sent_at_submission(bytes: u64) {
    add(AT_SUBMIT, 1);
    add(AT_SUBMIT_BYTES, bytes);
}

/// An object's first use: its bytes, `bytes`, went up to its new card side.
pub(crate) fn first_use(bytes: usize) {
    add(FIRST_USES, 1);
    add(FIRST_BYTES, bytes as u64);
}

/// An upload of an object's bytes found no upload memory (counted).
pub(crate) fn no_upload() {
    add(NO_UPLOAD, 1);
}

// ----- Counts -----

const CREATED: usize = 0;
const CREATED_BYTES: usize = CREATED + 2;
const OUT: usize = CREATED_BYTES + 2;
const RELEASED: usize = OUT + OUTS;
const STALE: usize = RELEASED + 1;
const FIRST_USES: usize = STALE + 1;
const FIRST_BYTES: usize = FIRST_USES + 1;
const CLOSES: usize = FIRST_BYTES + 1;
const CLOSE_BYTES: usize = CLOSES + 1;
const CLOSES_BEFORE_USE: usize = CLOSE_BYTES + 1;
const CLOSES_UNSEEN: usize = CLOSES_BEFORE_USE + 1;
const LOCKS: usize = CLOSES_UNSEEN + 1;
const LEFT: usize = LOCKS + 1;
const NO_UPLOAD: usize = LEFT + LEAVES;
const BORROWED_IN: usize = NO_UPLOAD + 1;
const BORROWED_IN_BYTES: usize = BORROWED_IN + 2;
const BORROWED_OUT: usize = BORROWED_IN_BYTES + 2;
const BORROWED_RELEASED: usize = BORROWED_OUT + OUTS;
const AT_SUBMIT: usize = BORROWED_RELEASED + 1;
const AT_SUBMIT_BYTES: usize = AT_SUBMIT + 1;
/// By [`Miss`] ([`MISSES`]).
const MISS: usize = AT_SUBMIT_BYTES + 1;
const N: usize = MISS + MISSES;

/// Since the start.
static EVER: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
/// As of the last frame line.
static SHOWN: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

#[inline]
fn add(what: usize, n: u64) {
    EVER[what].fetch_add(n, Relaxed);
}

/// The frame line of the objects (`LEONIDA_EVENT_MEMORY`): per frame, creations, uploads and objects that left;
/// objects alive and the bytes of their title ranges.
pub(crate) fn line(frames: f64) {
    if !ANY.load(Relaxed) || frames <= 0.0 {
        return;
    }
    let mut now = [0u64; N];
    for (i, n) in now.iter_mut().enumerate() {
        *n = EVER[i].load(Relaxed) - SHOWN[i].swap(EVER[i].load(Relaxed), Relaxed);
    }
    let per = |i: usize| now[i] as f64 / frames;
    let (alive, bytes) = {
        let map = objects();
        (map.values().filter(|o| o.in_class()).count(), map.values().filter(|o| o.in_class()).map(|o| o.len as u64).sum::<u64>())
    };
    tracing::info!(
        "buffer objects (LEONIDA_EVENT_MEMORY), per frame: {:.1} made ({:.1} borrowed), {:.1} released, {:.1} first uses ({:.0} KB), \
         {:.1} lock closes uploaded ({:.0} KB; {:.1} before use, {:.1} unseen), {:.1} write locks, {:.2} uploaded at the          submission of a list that used them under an open write lock ({:.0} KB), {:.2} left the class ({} read lock, {} shader \
         writes, {} copy destination, {} layer write), {:.2} left out by a GPU-write bind; {alive} alive, {:.1} MB",
        per(CREATED) + per(CREATED + 1),
        per(BORROWED_IN) + per(BORROWED_IN + 1),
        per(RELEASED) + per(BORROWED_RELEASED),
        per(FIRST_USES),
        per(FIRST_BYTES) / 1e3,
        per(CLOSES),
        per(CLOSE_BYTES) / 1e3,
        per(CLOSES_BEFORE_USE),
        per(CLOSES_UNSEEN),
        per(LOCKS),
        per(AT_SUBMIT),
        per(AT_SUBMIT_BYTES) / 1e3,
        now[LEFT..LEFT + LEAVES].iter().sum::<u64>() as f64 / frames,
        now[LEFT],
        now[LEFT + 1],
        now[LEFT + 2],
        now[LEFT + 3],
        per(OUT + Out::GpuWrite as usize),
        bytes as f64 / 1e6,
    );
    if now[NO_UPLOAD] > 0 {
        tracing::warn!("buffer objects: {} uploads found no upload memory", now[NO_UPLOAD]);
    }
}

// ----- The miss count -----

/// What an address the miss count found is.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum Miss {
    /// Begun inside a registered buffer and ending beyond it.
    Crossing = 0,
    /// Nothing known.
    Unknown = 1,
}

const MISSES: usize = 2;

#[cfg(feature = "diagnostics")]
const MISS_WORDS: [&str; MISSES] = ["begun inside a registered buffer and ending beyond it", "nothing known"];

/// The misses since the start by who asked and what the address was.
#[cfg(feature = "diagnostics")]
static MISSED: std::sync::Mutex<Vec<(&'static std::panic::Location<'static>, [u64; MISSES])>> =
    std::sync::Mutex::new(Vec::new());

/// Whether `[address, address + len)` is an ask the miss count takes: the address in one of the two heaps.
#[cfg(feature = "diagnostics")]
pub(crate) fn counts_miss(address: usize) -> bool {
    crate::regions::in_wc_heap(address, 0) || crate::regions::in_coherent(address, 0)
}

/// An ask for `[address, address + len)` made at `who` found no registered object; `what` the address is.
/// Counted; the first of each pair said with its address.
#[cfg(feature = "diagnostics")]
pub(crate) fn missed(address: usize, len: usize, who: &'static std::panic::Location<'static>, what: Miss) {
    add(MISS + what as usize, 1);
    seen::missed(address, address.saturating_add(len.max(1)));
    let first = {
        let mut by = MISSED.lock().unwrap_or_else(|e| e.into_inner());
        match by.iter_mut().find(|e| std::ptr::eq(e.0, who)) {
            Some(e) => {
                e.1[what as usize] += 1;
                e.1[what as usize] == 1
            }
            None => {
                let mut n = [0; MISSES];
                n[what as usize] = 1;
                by.push((who, n));
                true
            }
        }
    };
    if first {
        tracing::debug!(
            address = format_args!("{address:#x}"),
            len,
            asked_at = %who,
            "buffer objects: an ask in the two heaps found no registered object ({}; said once per asker and kind; \
             counted)",
            MISS_WORDS[what as usize]
        );
    }
}

/// The misses counted as asked at `file` and `line`, by [`Miss`] (tests).
#[cfg(all(test, feature = "diagnostics"))]
pub(crate) fn misses_at(file: &str, line: u32) -> [u64; MISSES] {
    let missed = MISSED.lock().unwrap_or_else(|e| e.into_inner());
    missed.iter().filter(|e| e.0.file() == file && e.0.line() == line).fold([0; MISSES], |n, e| [n[0] + e.1[0], n[1] + e.1[1]])
}

/// The misses by [`Miss`] as of the last [`report`].
#[cfg(feature = "diagnostics")]
static REPORTED: std::sync::Mutex<[u64; MISSES]> = std::sync::Mutex::new([0; MISSES]);

/// The misses by [`Miss`] since the start, and as of the last [`report`] (tests).
#[cfg(all(test, feature = "diagnostics"))]
pub(crate) fn misses_reported() -> ([u64; MISSES], [u64; MISSES]) {
    (std::array::from_fn(|i| EVER[MISS + i].load(Relaxed)), *REPORTED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The frame lines of the miss count, the creations seen in the two heaps ([`seen`]) and the watched rings
/// ([`rings`]) (diagnostics, `LEONIDA_EVENT_MEMORY`). The other counts of the objects are [`line`]'s.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    let ever: [u64; MISSES] = std::array::from_fn(|i| EVER[MISS + i].load(Relaxed));
    let d: [u64; MISSES] = {
        let mut last = REPORTED.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::array::from_fn(|i| ever[i] - last[i]);
        *last = ever;
        d
    };
    let misses: Vec<String> = (0..MISSES)
        .map(|i| format!("{} {:.1} ({} since the start)", MISS_WORDS[i], d[i] as f64 / frames, ever[i]))
        .collect();
    let by: Vec<String> = {
        let missed = MISSED.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<(&'static std::panic::Location<'static>, [u64; MISSES])> = missed.clone();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.iter().sum::<u64>()));
        rows.iter().take(12).map(|(at, n)| format!("{at} {}/{}", n[0], n[1])).collect()
    };
    tracing::debug!(
        "  buffer objects, the miss count (asks in the two heaps that found no registered object) per frame: {}; by who \
         asked since the start (crossing/unknown): {}",
        misses.join(", "),
        if by.is_empty() { "none".to_owned() } else { by.join(", ") },
    );
    seen::report();
    rings::report();
}

/// What `f` logs, at debug level and above (tests).
#[cfg(all(test, feature = "diagnostics"))]
pub(crate) fn captured(f: impl FnOnce()) -> String {
    let output = tempfile::NamedTempFile::new().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(output.reopen().unwrap())
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    std::fs::read_to_string(output.path()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(start: usize, len: usize) -> Arc<Object> {
        Object::new(start, len, 0x8, 0x4, Heap::WcHeap, false)
    }

    #[test]
    fn the_rule_leaves_out_gpu_writes_and_readbacks() {
        assert_eq!(decide(0x80, 0, 0x1000, 16), Err(Out::GpuWrite));
        assert_eq!(decide(0x104, 0, 0x1000, 16), Err(Out::GpuWrite));
        assert_eq!(decide(0x108, 0, 0x1000, 16), Err(Out::GpuWrite));
        assert_eq!(decide(0x8, 0x10, 0x1000, 16), Err(Out::Readback));
        assert_eq!(decide(0x8, 0, 0x1000, 16), Err(Out::Elsewhere));
    }

    #[test]
    fn registry_finds_leaves_and_releases() {
        let base = 0x6000_0000_0000usize;
        let a = make(base, 0x1000);
        let b = make(base + 0x2000, 0x1000);
        assert!(created(&a).is_empty());
        assert!(created(&b).is_empty());
        assert!(any());
        assert!(at(base).is_some());
        assert!(holding(base + 0xFFF).is_some());
        assert!(holding(base + 0x1000).is_none());
        assert!(class_holding(base, 0x1000).is_some());
        assert!(class_holding(base, 0x1001).is_none());
        // Another creation over `a` takes its place and says it was stale.
        let c = make(base + 0x800, 0x1000);
        let stale = created(&c);
        assert_eq!(stale.len(), 1);
        assert!(Arc::ptr_eq(&stale[0], &a));
        assert!(at(base).is_none());
        // A copy's destination takes the object out of the class once.
        destination(base + 0x2000, 8);
        assert!(!b.in_class());
        assert!(class_holding(base + 0x2000, 8).is_none());
        assert!(holding(base + 0x2000).is_some());
        assert!(released(base + 0x2000).is_some());
        assert!(released(base + 0x800).is_some());
        assert!(!meets(base, 0x4000));
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn holding_at_fault_does_not_wait_for_a_held_table() {
        // Addresses no other test uses; `created` sets ANY, without which
        // the fault form would return before reaching the lock.
        let base = 0x6600_0000_0000usize;
        let a = make(base, 0x1000);
        created(&a);
        let held = OBJECTS.write().unwrap_or_else(|e| e.into_inner());
        assert!(holding_at_fault(base).is_none());
        drop(held);
        assert!(holding_at_fault(base).is_some());
        released(base);
    }

    #[cfg(feature = "diagnostics")]
    #[test]
    fn a_miss_in_the_two_heaps_is_counted_by_who_asked_and_what_it_is() {
        let heap = 0x6500_0000_0000usize;
        crate::regions::test_wc_heap(heap, 0x10_0000);
        assert!(counts_miss(heap + 0x10));
        assert!(!counts_miss(heap + 0x10_0000), "past the heap");
        let here = std::panic::Location::caller();
        let crossing = EVER[MISS + Miss::Crossing as usize].load(Relaxed);
        missed(heap + 0x10, 0x20, here, Miss::Crossing);
        missed(heap + 0x40, 0x20, here, Miss::Unknown);
        missed(heap + 0x80, 0, here, Miss::Unknown);
        assert!(EVER[MISS + Miss::Crossing as usize].load(Relaxed) > crossing);
        let row = MISSED.lock().unwrap().iter().find(|e| std::ptr::eq(e.0, here)).map(|e| e.1);
        assert_eq!(row, Some([1, 2]));
        // The report's line says them by who asked.
        let log = captured(|| report(1.0));
        assert!(log.contains("buffer objects, the miss count (asks in the two heaps that found no registered object)"), "{log}");
        assert!(log.contains(&format!("{here} ")), "{log}");
    }

    #[test]
    fn locks_are_counted_open_and_closed() {
        let o = make(0x6100_0000_0000, 0x100);
        assert!(!lock_closing(&o));
        lock_opened(&o);
        lock_opened(&o);
        assert!(lock_closing(&o));
        assert!(lock_closing(&o));
        assert!(!lock_closing(&o));
    }

    #[test]
    fn borrowed_memory_over_a_live_object_is_refused() {
        let base = 0x6200_0000_0000usize;
        let owner = make(base, 0x1000);
        created(&owner);
        let alias = Object::new(base + 0x100, 0x100, 0x8, 0x0, Heap::Coherent, true);
        assert!(!created_borrowed(&alias));
        let apart = Object::new(base + 0x2000, 0x100, 0x8, 0x0, Heap::Coherent, true);
        assert!(created_borrowed(&apart));
        // An owned object's release leaves a borrowed one at that start alone.
        assert!(released(base + 0x2000).is_none());
        assert!(released_borrowed(base + 0x2000).is_some());
        assert!(released_borrowed(base).is_none());
        assert!(released(base).is_some());
    }
}
