//! The title's graphics heap as one buffer in the card's memory, fed from
//! title memory at the moments the title states a range of it written.
//!
//! Title memory stays what the title reads and writes. The heap's title
//! buffer (the title's resource over its transient pool, frame heaps and
//! pools) gets one buffer in the card's memory, which shaders bind and
//! which is the layer's only copy of it (`crate::shadow`, the fed heap).
//! Its whole range goes up once when it is made ([`fill`]). After that the
//! title-side hooks call [`written`] with each range the title announces:
//! the bytes are taken from title memory into upload memory at once, on the
//! caller's thread, and a copy of them into the card buffer is queued.
//! Ahead of every host submission the copies queued so far go to the copy
//! queue (`crate::host`, `Host::copy_send`), and the submission's queue
//! waits for them (`Host::behind_copies`). Nothing comes back from the card
//! and nothing is compared: the card's own writes live in the card buffer
//! alone, and the ranges the card alone writes (the title's frame heaps 4
//! and 5, [`cards_own`]) are never a copy's destination.
//!
//! The feed knows nothing of the title's structures: the hooks turn the
//! title's calls into byte ranges.
//!
//! The title's threads announce thousands of ranges a frame, many at once, so
//! the feed is in lanes ([`FEEDS`]), each with its lock and its queue, and a
//! thread announces on a lane of its own choosing. The lanes' copies are put
//! back in one order, the one their announcements came in, when a submission
//! takes them all ([`gather`]; why that order holds: [`Feed`]).
//!
//! A lane's lock protects what the lane holds; upload memory is made with
//! no lock held, since every submission takes the locks, and the range it
//! was made for is worked out again under the lock before it is cut
//! (`Feed`).
//!
//! `LEONIDA_FEED_SHARED_UPLOAD=0`, `LEONIDA_FEED_LANES=0` and
//! `LEONIDA_FEED_GROUP=0` together leave one lane whose copies go as they were
//! queued, their bytes still read after its lock: for the feed as it was
//! before 2.0.8, with the bytes read under the lock, `LEONIDA_HEAP_TAKE_LOCKED=1`
//! is needed as well.
//!
//! What orders the copies (a lane's announcement, [`Feed::announce`]; the
//! take of all lanes, [`gather`]; the card's own ranges, [`tell_own`]) takes
//! the lanes it works on and knows no Direct3D, so the tests run it as it is.
//!
//! Diagnostics builds, `LEONIDA_HEAP_CHECK=1`: the feed keeps a model in
//! the PC's memory of every byte it queued, the first fill's included, and
//! at each flip ([`flipped`]) compares title memory with it over the heap's
//! range but the transient pool ([`transient_pool`]), whose pages of
//! contexts still recording differ rightly. A difference is a CPU write no
//! announcement carried; one in the card's own ranges is a CPU write where
//! the design has the CPU write nothing. And at each list's submission
//! ([`Reads`]) it compares title memory with the model over the ranges of
//! the heap the list's binds read, the transient pool's included: a
//! difference there is bytes a list is sent to read that had not gone up
//! as they are, announced after the list or written after their
//! announcement.
//!
//! Such a difference is one of three things, which the submission alone
//! cannot tell apart: bytes the title wrote for the list's frame and
//! announced only after the submission (the card is stale for the list);
//! bytes inside a wide view that no shader of the list reads; bytes the
//! title already wrote for a later frame, or a list submitted late (a part
//! a queue held behind a wait). So each differing range is said with the
//! list's host queue, whether it is a released part, how many frame-heap
//! flips lie between the recording of its binds and its submission, the
//! program whose bind asked and the runs of differing bytes in it (where in
//! a view they lie); and it is followed ([`Follow`]) to the announcements
//! that cover its runs afterwards: which announcement, before the list's
//! flight landed or by which flip, and whether it carried the bytes the
//! list was sent beside, or never within [`FOLLOW_FLIPS`] flips.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::{CopyClass, CopyRef};
use crate::shadow::Shadow;
use crate::staging::{Made, Piece, Staging, Want};

mod queue;
#[cfg(test)]
pub(crate) use queue::settle;
pub(crate) use queue::{Cut, Queued};
use queue::{Gathered, Place, Queue};

/// What the title's announcement was (for the counts only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A cache write-back of cached heap memory.
    WriteBack,
    /// The frame heaps' flip: what was allocated after the write-back job.
    Flip,
    /// A transient page released.
    TransientRelease,
    /// A kept transient page at a kick, up to its cursor.
    TransientKick,
    /// A transient page its context retired and still holds, at the enqueue
    /// of lists that read it.
    TransientRetired,
    /// The material constants pool.
    Material,
    /// The record pool.
    RecordPool,
    /// The instance lists a view's finish job fills (frame heap 5).
    InstanceLists,
    /// A write of the layer's own into title memory ([`layer_wrote`]).
    Layer,
}

#[cfg(feature = "diagnostics")]
impl Event {
    /// The announcement in words, for the check's lines.
    fn words(self) -> &'static str {
        match self {
            Event::WriteBack => "a cache write-back",
            Event::Flip => "the frame heaps' flip",
            Event::TransientRelease => "a transient release",
            Event::TransientKick => "a transient kick",
            Event::TransientRetired => "a retired transient page at an enqueue",
            Event::Material => "the material constants",
            Event::RecordPool => "the record pool",
            Event::InstanceLists => "a view's instance lists",
            Event::Layer => "a write of ours",
        }
    }
}

/// How many [`Event`]s there are.
const EVENTS: usize = 9;

/// Whether the title-side hooks are all in ([`hooked`]).
static HOOKED: AtomicBool = AtomicBool::new(false);

/// Whether the heap is not fed: said once, at the first ask for its title
/// buffer that finds it cannot be ([`feeding`], [`refused`]).
static NOT_FED: AtomicBool = AtomicBool::new(false);

/// The title-side hooks are all in: announcements will come. Without this
/// the heap is not fed.
pub fn hooked() {
    HOOKED.store(true, Ordering::Relaxed);
}

/// Whether the heap is fed here (or is to be, once its title buffer is
/// asked for): otherwise a hook has nothing to tell.
pub fn on() -> bool {
    HOOKED.load(Ordering::Relaxed) && !NOT_FED.load(Ordering::Acquire)
}

/// A title buffer `[start, start + len)` of the graphics heap is asked for
/// a copy (`crate::shadow`): whether the heap is fed. Says once why not.
pub(crate) fn feeding(start: u64, len: u64) -> bool {
    if NOT_FED.load(Ordering::Acquire) {
        return false;
    }
    if made() {
        return true;
    }
    if !HOOKED.load(Ordering::Relaxed) {
        refused(
            start,
            len,
            "the heap events' hooks, the title's statements that a range of the heap is written, are not all in \
             for this build (`apps/leonida` `heap_events`)",
        );
        return false;
    }
    if !crate::titleviews::shown(start as usize, len as usize) {
        refused(start, len, "the runtime's views do not show all of its memory");
        return false;
    }
    true
}

/// The heap is not fed from now on, for `why`: each title buffer in it has
/// a host copy of its own, as other title memory (said once).
pub(crate) fn refused(start: u64, len: u64, why: &str) {
    if !NOT_FED.swap(true, Ordering::AcqRel) {
        tracing::warn!("the title's graphics heap {start:#x}+{len:#x} is not fed, its buffers have host copies of their own: {why}");
    }
}

/// Whether the card buffer is made ([`fill`]).
pub(crate) fn made() -> bool {
    RANGE[1].load(Ordering::Acquire) != 0
}

/// A title buffer `[start, start + len)` of the graphics heap that the fed
/// heap does not hold has a host copy of its own beside it (said once: the
/// heap has one title buffer over all of it, and that is what is fed).
pub(crate) fn beside(start: u64, len: u64) {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::warn!(
            "the title's graphics heap: a title buffer {start:#x}+{len:#x} outside the fed heap's range has a host copy of its own (said once)"
        )
    });
}

/// A named part of the heap's title memory, `[from, to)`, for the check's
/// report ([`regions`]).
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub name: &'static str,
    pub from: usize,
    pub to: usize,
}

/// What a drain took ([`gather`]): the copies queued so far, in order, the
/// upload memory they read, and the card buffer they write.
pub(crate) struct Drained {
    /// Whether the copies write no byte twice and lie in the order of the
    /// card buffer's bytes ([`queue::settle`]).
    grouped: bool,
    pub(crate) copies: Vec<Queued>,
    pub(crate) pieces: Vec<Cut<ID3D12Resource>>,
    to: ID3D12Resource,
}

impl Drained {
    /// The copies as the copy queue takes them: both buffers borrowed, no
    /// reference counted per copy.
    pub(crate) fn refs(&self) -> impl Iterator<Item = CopyRef<'_>> {
        self.copies.iter().map(|q| CopyRef {
            class: CopyClass::Heap,
            to: &self.to,
            from: &self.pieces[q.piece as usize].buffer,
            offset: q.offset,
            at: q.at,
            len: q.len,
        })
    }

    /// How many of the copies are grouped: all or none
    /// (`Host::copy_send_refs`).
    pub(crate) fn grouped(&self) -> usize {
        if self.grouped { self.copies.len() } else { 0 }
    }

    /// The upload buffers that are pieces of their own, and their bytes: for
    /// the caller to retire once the copies are sent (an arena's piece goes
    /// back by its arena).
    pub(crate) fn own_buffers(self) -> impl Iterator<Item = (ID3D12Resource, u64)> {
        self.pieces.into_iter().filter(|p| p.arena.is_none()).map(|p| (p.buffer, p.bytes))
    }
}

/// The card buffer and what it is of.
struct Heap {
    /// Title memory `[start, end)`: the heap's title buffer ([`RANGE`], for
    /// the check's reading).
    #[cfg(feature = "diagnostics")]
    start: usize,
    #[cfg(feature = "diagnostics")]
    end: usize,
    /// Its copy, the fed heap (`Shadow::fed`), which holds the card buffer.
    shadow: Arc<Shadow>,
}

/// One lane of the feed, under its lock: an announcement queues its copy
/// under the lock of its thread's lane ([`my_lane`]), and takes its bytes once
/// it has let it go ([`Taking`]).
///
/// The order of the copies. Each gets a number under the lane's lock, before
/// any of its bytes is read ([`next_seq`], one counter for all lanes). A drain
/// holds every lane's lock at once ([`hold_all`]), so it takes every copy
/// numbered so far and no later one, and puts them in the order of their
/// numbers. Where the title wrote bytes again after an announcement of them
/// (A, then the write, then B), B is numbered after A whatever lanes the two
/// came on, and B's bytes are read after its number was given, so after the
/// write: the last copy of a byte holds what its last announcement stated,
/// and a drain that takes B has taken A, so that A's copy never goes up in a
/// later send than B's. Announcements of the same bytes at the same moment
/// have no order of their own; each of their copies holds bytes read after
/// its own number, as they did with one lock.
///
/// A submission that takes the queue waits for the bytes of the copies in it
/// once it has let the locks go ([`Readers`], [`readers_done`]).
///
/// The locks protect what the lanes hold; the host's calls that make memory
/// (upload memory, `crate::staging`) are made with no lock held, since every
/// submission takes these locks ([`send`]). Where a range needs upload memory
/// not yet made, the announcement lets the lock go, has it made, takes the
/// lock again and goes on from that range ([`written`], [`fill`]).
///
/// Locks are taken in one order: lanes by their index, then [`STAGING`].
struct Feed<B = ID3D12Resource> {
    /// Set on the first lane only.
    heap: Option<Heap>,
    queue: Queue<B>,
    /// The ranges the card alone writes, `[from, to)`, sorted and apart
    /// ([`cards_own`]): each lane has them all.
    cards_own: Vec<(usize, usize)>,
    /// The readers of the copies queued since the last drain ([`Readers`]),
    /// once one is queued with its bytes taken after the lock.
    readers: Option<Arc<Readers>>,
    /// Since the last frame line: per [`Event`], copies queued and their
    /// bytes ([`COUNTS`]).
    counts: [u64; 2 * EVENTS],
    /// The heap's named parts ([`regions`]), for the check's report. This
    /// and what follows on the first lane only, the one lane there is with
    /// the check.
    #[cfg(feature = "diagnostics")]
    regions: Vec<Region>,
    /// With the check ([`check_on`]): the heap's bytes as the feed queued
    /// them, from the heap's start.
    #[cfg(feature = "diagnostics")]
    model: Option<Vec<u8>>,
    /// With the check: the differing ranges of lists' reads being followed
    /// to the announcements that cover them.
    #[cfg(feature = "diagnostics")]
    follow: Follow,
}

impl<B: PartialEq> Feed<B> {
    const fn new() -> Self {
        Feed {
            heap: None,
            queue: Queue::new(),
            cards_own: Vec::new(),
            readers: None,
            counts: [0; 2 * EVENTS],
            #[cfg(feature = "diagnostics")]
            regions: Vec::new(),
            #[cfg(feature = "diagnostics")]
            model: None,
            #[cfg(feature = "diagnostics")]
            follow: Follow::new(),
        }
    }
}

/// How many lanes there are ([`lanes`]: how many are used).
const LANES: usize = 8;

/// A lane on cache lines of its own.
#[repr(align(128))]
struct Lane<B = ID3D12Resource>(Mutex<Feed<B>>);

static FEEDS: [Lane; LANES] = [const { Lane(Mutex::new(Feed::new())) }; LANES];

/// The upload memory all lanes cut from: a small announcement only where its
/// lane's shared piece is full ([`Queue::room`]).
static STAGING: Mutex<Staging> = Mutex::new(Staging::new("upload memory of the fed graphics heap", uploads_made));

fn staging() -> std::sync::MutexGuard<'static, Staging> {
    STAGING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The lanes used: all, or the first alone with `LEONIDA_FEED_LANES=0`, and
/// with the check, whose model is changed and compared under one lock.
fn lanes() -> usize {
    static USED: OnceLock<usize> = OnceLock::new();
    *USED.get_or_init(|| {
        #[cfg(feature = "diagnostics")]
        if check_on() {
            return 1;
        }
        if crate::perf_flags::feed_lanes() { LANES } else { 1 }
    })
}

/// The lane this thread announces on: given in turn at its first
/// announcement.
// Adapted from skuza-oss/vodka (v0.7.6, the fed heap's eight queues: a queue
// for each thread in turn, one number across them, all held at a
// submission), GPL-3.0-or-later.
fn my_lane() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    thread_local! {
        static MINE: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    }
    if MINE.get() == usize::MAX {
        MINE.set(NEXT.fetch_add(1, Ordering::Relaxed) % LANES);
    }
    MINE.get() % lanes()
}

/// The number of the next copy queued, under its lane's lock ([`Feed`]).
fn next_seq() -> u64 {
    #[repr(align(128))]
    struct Seq(AtomicU64);
    static SEQ: Seq = Seq(AtomicU64::new(0));
    // Not relaxed: a copy numbered after another is queued by a thread that
    // sees what came before that number.
    SEQ.0.fetch_add(1, Ordering::AcqRel)
}

/// The transient pool's title range `[from, to)` ([`transient_pool`]).
static TRANSIENT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The title's transient pool is `[range.0, range.1)` of title memory: the
/// check leaves it out ([`flipped`]).
pub fn transient_pool(range: (usize, usize)) {
    TRANSIENT[0].store(range.0 as u64, Ordering::Relaxed);
    TRANSIENT[1].store(range.1 as u64, Ordering::Relaxed);
}

/// `LEONIDA_HEAP_CHECK=1` (diagnostics builds): the check of what went up
/// against title memory, at each flip and at each list's submission.
#[cfg(feature = "diagnostics")]
pub(crate) fn check_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_HEAP_CHECK").is_some_and(|v| v == "1"))
}

/// The first lane: what only it holds.
#[cfg(feature = "diagnostics")]
fn feed() -> Held<'static, Feed> {
    lane(0)
}

/// The lanes announcements go to ([`lanes`]).
fn used() -> &'static [Lane] {
    &FEEDS[..lanes()]
}

/// Lane `i`, its lock taken.
fn lane(i: usize) -> Held<'static, Feed> {
    hold(&FEEDS[i])
}

/// A lane, its lock taken.
fn hold<B>(lane: &Lane<B>) -> Held<'_, Feed<B>> {
    let lane = &lane.0;
    if stats_on() {
        match lane.try_lock() {
            Ok(held) => return Held::new(held),
            Err(std::sync::TryLockError::Poisoned(e)) => return Held::new(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                let since = std::time::Instant::now();
                let held = lane.lock().unwrap_or_else(|e| e.into_inner());
                LOCK[LOCK_WAITS].fetch_add(1, Ordering::Relaxed);
                LOCK[LOCK_WAIT_US].fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
                return Held::new(held);
            }
        }
    }
    Held::new(lane.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Every one of `lanes`, all held at once, taken by their index.
fn hold_all<B>(lanes: &[Lane<B>]) -> Vec<Held<'_, Feed<B>>> {
    lanes.iter().map(hold).collect()
}

/// With [`stats_on`], since the last frame line: a lane's lock found taken,
/// and the microseconds waited for it.
static LOCK: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
const LOCK_WAITS: usize = 0;
const LOCK_WAIT_US: usize = 1;

/// A lane's lock held (or, in the tests, a lock standing for it): in
/// tests, counted on its thread, so that a drain that would wait for its
/// readers with it held fails ([`readers_done`]).
struct Held<'a, T>(std::sync::MutexGuard<'a, T>);

impl<'a, T> Held<'a, T> {
    fn new(guard: std::sync::MutexGuard<'a, T>) -> Self {
        #[cfg(test)]
        tests::hook::HELD.with(|h| h.set(h.get() + 1));
        Held(guard)
    }
}

#[cfg(test)]
impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        tests::hook::HELD.with(|h| h.set(h.get() - 1));
    }
}

impl<T> std::ops::Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

pub(crate) fn trim_uploads(finished: u64, now: u64) {
    let released = match STAGING.try_lock() {
        Ok(mut staging) => staging.trim(finished, now),
        Err(_) => return,
    };
    if !released.is_empty() {
        tracing::debug!(arenas = released.len(), "fed graphics heap: released idle upload arenas");
    }
}

/// The heap's title range `[start, end)` once its card buffer is made (0, 0
/// before): asked with no lock. Set once, with every lane's lock held.
static RANGE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether copies are queued (asked at every submission).
static QUEUED: AtomicBool = AtomicBool::new(false);

/// Since the last frame line: per [`Event`], copies queued and their bytes
/// (each lane counts its own, [`Feed::counts`]: none here);
/// then ranges refused (in the card's own memory) and their bytes; ranges
/// dropped before the card buffer was made and their bytes; reads of title
/// memory that faulted and went through the kernel; nanoseconds the
/// lanes' locks were held by announcements ([`timed`]).
static COUNTS: [AtomicU64; 2 * EVENTS + 6] = [const { AtomicU64::new(0) }; 2 * EVENTS + 6];
const REFUSED: usize = 2 * EVENTS;
const DROPPED: usize = 2 * EVENTS + 2;
const FAULTED: usize = 2 * EVENTS + 4;
const HELD_NS: usize = 2 * EVENTS + 5;

/// Whether the time announcements hold their lane's lock is taken (two reads
/// of the clock for each): where the lines that say it are.
fn timed() -> bool {
    cfg!(feature = "diagnostics") || stats_on()
}

fn count(at: usize, n: u64) {
    COUNTS[at].fetch_add(n, Ordering::Relaxed);
}

/// Upload buffers made for the feed since the start: arenas, buffers of
/// their own; and their bytes.
static MADE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// [`Staging`]'s note of an upload buffer made.
fn uploads_made(arena: bool, bytes: u64) {
    let i = usize::from(!arena);
    MADE[i].fetch_add(1, Ordering::Relaxed);
    MADE[2 + i].fetch_add(bytes, Ordering::Relaxed);
}

/// Copies `len` bytes of title memory at `src` into `dst` (upload memory
/// of ours). The source lies in the heap's range, which the runtime's views
/// showed whole when the card buffer was made and which stays reserved for
/// the run, so it is read where it is; a fault all the same goes to the
/// kernel's read, and a range the kernel cannot read either is zeros.
fn take(src: usize, dst: *mut u8, len: usize) {
    #[cfg(test)]
    let _read = tests::hook::Read;
    if crate::safecopy::copy_known(src as *const u8, dst, len) {
        return;
    }
    count(FAULTED, 1);
    // SAFETY: `dst` is mapped upload memory of `len` bytes, cut for this
    // range alone and written only by this thread.
    let into = unsafe { std::slice::from_raw_parts_mut(dst, len) };
    if !crate::host::read_title(src as *const u8, into) {
        into.fill(0);
    }
}

/// Where announcements' upload memory comes from: the feed's staging, or the
/// tests' own.
trait Upload<B> {
    /// Upload memory not yet made.
    type Want;
    /// Whether memory was made for the range at hand ([`Queue::room`]).
    fn fresh(&self) -> bool;
    /// A piece of `bytes`, its offset in its buffer and where the CPU writes
    /// it; on an error nothing changed.
    fn cut(&mut self, bytes: u64) -> Result<(Cut<B>, u64, *mut u8), Self::Want>;
}

/// [`STAGING`], and the upload memory made for a [`Want`] with the locks let
/// go, taken first; what of it is not used stays there for the caller to drop
/// with the lock let go.
struct FromStaging<'a>(&'a mut Option<Made>);

impl Upload<ID3D12Resource> for FromStaging<'_> {
    type Want = Want;

    fn fresh(&self) -> bool {
        self.0.is_some()
    }

    fn cut(&mut self, bytes: u64) -> Result<(Cut<ID3D12Resource>, u64, *mut u8), Want> {
        let Piece { buffer, offset, data, arena } = staging().cut_from(bytes, self.0)?;
        Ok((Cut { buffer, arena, bytes }, offset, data))
    }
}

/// `LEONIDA_HEAP_TAKE_LOCKED=1`: an announcement takes its bytes with the
/// feed's lock held, as before (for comparison).
fn take_locked() -> bool {
    static LOCKED: OnceLock<bool> = OnceLock::new();
    *LOCKED.get_or_init(|| std::env::var_os("LEONIDA_HEAP_TAKE_LOCKED").is_some_and(|v| v == "1"))
}

/// The readers of one drain's copies: the copies queued between two drains
/// whose bytes are taken once the feed's lock is let go ([`Taking`]). One
/// more under the feed's lock ([`Taking::later`]), one less when a copy's
/// bytes are there ([`Taking::now`]). The feed holds the one copies are
/// queued against ([`Feed::readers`]); a drain takes it with the queue,
/// under the lock, and waits for it with the lock let go ([`readers_done`]).
///
/// Why no reader writes memory that is freed or used again, and why no
/// thread waits for another that waits for it:
///
/// - A reader writes only the upload piece cut for its own range, under the
///   same section of the feed's lock that queued its copy and counted it on
///   the feed's current `Readers`. The drain that takes that copy takes, in
///   its own section of the lock, that same `Readers` (no other section
///   came between: the reader's section held the lock), so its count
///   includes this reader before the drain lets the lock go.
/// - The piece's arena is used again only once the submission the drain
///   gives it to has finished on the card (`Staging::taken`, `trim`), and
///   that submission is sent only after [`readers_done`] returned, which is
///   after the count fell to 0 (Acquire, against each reader's Release once
///   its bytes are written). So every reader of a drained copy has written
///   its last byte before its memory is given to the card or can be cut
///   again; and the card's copy reads exactly the bytes the reader wrote,
///   as when the drain waited with the lock held.
/// - The drain waits with no feed lock held ([`readers_done`] lets go of
///   the guard it is given first). A reader, between counting itself and
///   its last byte, holds no lock and takes none: [`take`] reads title
///   memory into ours (in place, or through the kernel), nothing more. So a
///   reader never waits for the drainer, and the drainer waits only for
///   readers: no cycle. Announcements go on meanwhile: theirs count on the
///   feed's new `Readers`, which this drain does not wait for.
/// - Submissions are sent one after another (`Host::submit` holds
///   `submitted`), so drains give their copies to the copy queue in the
///   order they took them, as before; a later drain's copies of the same
///   bytes land after, and hold bytes read after their own announcements.
#[derive(Default)]
struct Readers {
    /// Those whose bytes are not all there.
    at_work: AtomicUsize,
    /// Whether the drain sleeps until the last is done ([`Readers::sleep`]).
    awaited: AtomicBool,
}

impl Readers {
    /// One reader done: the last one wakes the drain that sleeps for it.
    /// (Both atomics in one total order with [`Readers::sleep`]'s: either the
    /// reader finds the drain asleep, or the drain finds no reader left. The
    /// reader's own count keeps `self` alive over the wake.)
    fn one_done(&self) {
        if self.at_work.fetch_sub(1, Ordering::SeqCst) == 1 && self.awaited.load(Ordering::SeqCst) {
            crate::fence::wake_address(self.at_work.as_ptr().cast());
        }
    }

    /// Sleeps until no reader is at work.
    fn sleep(&self) {
        self.awaited.store(true, Ordering::SeqCst);
        loop {
            let left = self.at_work.load(Ordering::SeqCst);
            if left == 0 {
                return;
            }
            // SAFETY: two live, aligned words of the size given. Back after a
            // millisecond at most, where address waits are missing too.
            unsafe {
                crate::fence::wait_on_address(
                    self.at_work.as_ptr().cast(),
                    std::ptr::from_ref(&left).cast(),
                    size_of::<usize>(),
                    1,
                )
            };
        }
    }
}

/// One copy's reader done: one less on its drain's [`Readers`], also when
/// the reader unwinds (a count left up would hold its drain for good).
struct ReaderDone<'a>(&'a Readers);

impl Drop for ReaderDone<'_> {
    fn drop(&mut self) {
        self.0.one_done();
    }
}

/// The bytes of copies queued in one section of the feed's lock, taken when
/// it has been let go: the title's threads announce thousands of ranges a
/// frame, and one copying kept every other waiting.
struct Taking {
    /// Title memory, upload memory of ours, length.
    ranges: [(usize, *mut u8, usize); 4],
    len: usize,
    /// Of `ranges`, those taken.
    next: usize,
    /// The drain's readers these count on (the feed's at the section).
    readers: Option<Arc<Readers>>,
}

impl Taking {
    fn new() -> Taking {
        Taking { ranges: [(0, std::ptr::null_mut(), 0); 4], len: 0, next: 0, readers: None }
    }

    /// The bytes `[from, from + len)` are to go to `data`, whose copy is
    /// being queued under the feed's lock; `open`: the feed's
    /// [`Readers`]. False when no more are held: the caller takes them now.
    fn later(&mut self, open: &mut Option<Arc<Readers>>, from: usize, data: *mut u8, len: usize) -> bool {
        let Some(slot) = self.ranges.get_mut(self.len) else { return false };
        let open = open.get_or_insert_with(Arc::default);
        // One section of the lock between two `now`s: one drain's readers.
        debug_assert!(self.readers.as_ref().is_none_or(|r| Arc::ptr_eq(r, open)));
        open.at_work.fetch_add(1, Ordering::Relaxed);
        if self.readers.is_none() {
            self.readers = Some(Arc::clone(open));
        }
        *slot = (from, data, len);
        self.len += 1;
        true
    }

    /// Takes them, with the feed's lock let go. Also when the caller
    /// unwinds ([`Drop`]), from where it was.
    fn now(&mut self) {
        // Kept in `self` until the last is taken: an unwinding reader's
        // `Drop` goes on from where it was.
        let Some(readers) = self.readers.as_ref() else { return };
        let started = stats_on().then(std::time::Instant::now);
        while self.next < self.len {
            let (from, data, len) = self.ranges[self.next];
            self.next += 1;
            let _done = ReaderDone(readers);
            #[cfg(test)]
            tests::hook::reading(data);
            take(from, data, len);
            #[cfg(test)]
            tests::hook::taken(data);
        }
        (self.len, self.next, self.readers) = (0, 0, None);
        if let Some(started) = started {
            DRAIN[TAKEN_US].fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        }
    }
}

impl Drop for Taking {
    fn drop(&mut self) {
        self.now();
    }
}

/// Whether the drains' and readers' counters are said ([`drain_line`]):
/// `LEONIDA_PHASE_STATS=1` or `LEONIDA_CARD_TIMES`.
fn stats_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LEONIDA_PHASE_STATS").is_ok_and(|v| v.trim() == "1") || crate::cardzones::times()
    })
}

/// Since the last frame line: drains that took copies read after the lock
/// ([`Readers`]); of them, those that found readers still at work and
/// waited, the microseconds waited, the longest wait (not per frame), the
/// waits past the spin (readers off their processor); the microseconds
/// readers took bytes after the lock (with [`stats_on`] only); the waits that
/// slept ([`Readers::sleep`]).
static DRAIN: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
const DRAINS: usize = 0;
const WAITS: usize = 1;
const WAIT_US: usize = 2;
const LONGEST_US: usize = 3;
const PAST_SPIN: usize = 4;
const TAKEN_US: usize = 5;
const SLEPT: usize = 6;

/// A drain's end of [`Readers`], of each lane it took from: lets go of `held`
/// (the lanes' locks), then waits until every reader of the copies it took has
/// written their bytes.
/// Called by every drain, between taking the queue and giving it to the
/// card ([`take_for_send`], [`send`]: `Host::submit`, the thread that
/// submits).
fn readers_done<G>(held: G, readers: impl IntoIterator<Item = Arc<Readers>>) {
    drop(held);
    let readers: Vec<Arc<Readers>> = readers.into_iter().collect();
    if readers.is_empty() {
        return;
    }
    DRAIN[DRAINS].fetch_add(1, Ordering::Relaxed);
    let busy = || readers.iter().any(|r| r.at_work.load(Ordering::Acquire) != 0);
    if !busy() {
        return;
    }
    #[cfg(test)]
    tests::hook::waiting();
    let since = std::time::Instant::now();
    let mut turns = 0u32;
    while busy() {
        turns += 1;
        if turns < 256 {
            std::hint::spin_loop();
        } else if turns < 320 {
            std::thread::yield_now();
        } else {
            // A reader off its processor, perhaps for want of one: this
            // thread holds the submission lock, so it gives its own up until
            // the last reader wakes it.
            for r in &readers {
                r.sleep();
            }
        }
    }
    let us = since.elapsed().as_micros() as u64;
    DRAIN[WAITS].fetch_add(1, Ordering::Relaxed);
    DRAIN[WAIT_US].fetch_add(us, Ordering::Relaxed);
    DRAIN[LONGEST_US].fetch_max(us, Ordering::Relaxed);
    DRAIN[PAST_SPIN].fetch_add(u64::from(turns >= 256), Ordering::Relaxed);
    DRAIN[SLEPT].fetch_add(u64::from(turns >= 320), Ordering::Relaxed);
}

/// Since the last frame line: drains that took copies; the copies queued in
/// them; the upload pieces cut for them and their bytes; the announcements
/// that shared a piece with others (`LEONIDA_FEED_SHARED_UPLOAD`); the copies
/// given to the copy queue once grouped (`LEONIDA_FEED_GROUP`) and their
/// bytes; the drains not grouped; the nanoseconds taken to put them in order.
static SENT: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];

/// Counts what a drain takes ([`SENT`]).
fn sent(all: &Gathered<ID3D12Resource>, queued: usize, grouped: bool, ordering: u64) {
    if !stats_on() {
        return;
    }
    let cut = all.pieces.iter().map(|p| p.bytes).sum();
    let bytes = all.copies.iter().map(|q| q.len).sum();
    let counts = [
        1,
        queued as u64,
        all.pieces.len() as u64,
        cut,
        all.in_shared,
        all.copies.len() as u64,
        bytes,
        u64::from(!grouped),
        ordering,
    ];
    for (sum, n) in SENT.iter().zip(counts) {
        sum.fetch_add(n, Ordering::Relaxed);
    }
}

/// Behind [`line`], with [`stats_on`]: what the drains took.
fn sent_line(frames: f64, held_ns: u64) {
    let l = LOCK.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    let c = SENT.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    if !stats_on() {
        return;
    }
    tracing::info!(
        "the fed graphics heap's drains per frame: {:.1} drains of {:.1} copies queued, {:.1} ({:.2} MB) once grouped \
         (LEONIDA_FEED_GROUP; {:.1} drains not grouped), put in order in {:.0} microseconds; {:.1} upload pieces cut \
         for them ({:.2} MB), {:.1} announcements in shared ones (LEONIDA_FEED_SHARED_UPLOAD); {} lanes \
         (LEONIDA_FEED_LANES), their locks held by announcements for {:.0} microseconds, found taken {:.1} times and \
         waited for {:.0} microseconds, all threads together",
        c[0],
        c[1],
        c[5],
        c[6] / 1e6,
        c[7],
        c[8] / 1e3,
        c[2],
        c[3] / 1e6,
        c[4],
        lanes(),
        held_ns as f64 / 1e3 / frames,
        l[LOCK_WAITS],
        l[LOCK_WAIT_US],
    );
}

/// Behind [`line`], with [`stats_on`]: the drains' waits for readers.
fn drain_line(frames: f64) {
    let c = DRAIN.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    if !stats_on() {
        return;
    }
    let n = |v: u64| v as f64 / frames;
    tracing::info!(
        "the fed graphics heap's reads after its lock per frame: {:.1} drains with such copies (all by the submitting \
         thread, Host::submit), {:.2} waited for readers, {:.0} microseconds waited (longest since the last line {} \
         microseconds), {:.2} waits past the spin, {:.2} of them asleep; readers took bytes for {:.0} microseconds",
        n(c[DRAINS]),
        n(c[WAITS]),
        n(c[WAIT_US]),
        c[LONGEST_US],
        n(c[PAST_SPIN]),
        n(c[SLEPT]),
        n(c[TAKEN_US]),
    );
}

impl<B: PartialEq> Feed<B> {
    /// Queues a copy ([`Queue::push`]) and says so ([`queued`]).
    fn push_queued(&mut self, place: &Place, at: u64, len: u64, seq: u64) {
        let was_empty = self.queue.copies.is_empty();
        self.queue.push(place, at, len, seq);
        if was_empty {
            QUEUED.store(true, Ordering::Release);
        }
    }

    /// Title bytes `[from, to)` of the heap into upload memory (by `later`,
    /// where there is one, once the lock is let go), and their copy queued,
    /// in this one section of the lane's lock. `Err`: the range needs upload
    /// memory not yet made, and nothing was taken or queued.
    fn queue<U: Upload<B>>(
        &mut self,
        start: usize,
        from: usize,
        to: usize,
        upload: &mut U,
        later: Option<&mut Taking>,
    ) -> Result<(), U::Want> {
        let len = (to - from) as u64;
        let share = crate::perf_flags::feed_shared_upload();
        let place = self.queue.room(len, share, upload.fresh(), |bytes| upload.cut(bytes))?;
        let data = place.data;
        // Before the bytes are read ([`Feed`]).
        let seq = next_seq();
        // With the check: taken into the model, and from there into the
        // upload memory (write-combined: not read back).
        #[cfg(feature = "diagnostics")]
        if let Some(model) = &mut self.model {
            let beside = &mut model[from - start..to - start];
            take(from, beside.as_mut_ptr(), to - from);
            // SAFETY: `data` is mapped upload memory of `to - from` bytes,
            // apart from the model.
            unsafe { std::ptr::copy_nonoverlapping(beside.as_ptr(), data, to - from) };
            self.push_queued(&place, (from - start) as u64, len, seq);
            return Ok(());
        }
        if !later.is_some_and(|t| t.later(&mut self.readers, from, data, to - from)) {
            take(from, data, to - from);
        }
        self.push_queued(&place, (from - start) as u64, len, seq);
        Ok(())
    }

    /// An announcement's section of the lane's lock: what of `[from, to)`, in
    /// the heap from title address `start`, is not the card's own is queued
    /// ([`Feed::queue`]) and counted. How many bytes were, and the upload
    /// memory wanted for the rest with the address it begins at, if it took
    /// some not yet made.
    fn announce<U: Upload<B>>(
        &mut self,
        start: usize,
        (from, to): (usize, usize),
        event: Event,
        upload: &mut U,
        mut later: Option<&mut Taking>,
    ) -> (usize, Option<(U::Want, usize)>) {
        let mut kept = 0;
        for (a, b) in outside(from, to, &self.cards_own) {
            if let Err(want) = self.queue(start, a, b, upload, later.as_deref_mut()) {
                return (kept, Some((want, a)));
            }
            kept += b - a;
            self.counts[2 * event as usize] += 1;
            self.counts[2 * event as usize + 1] += (b - a) as u64;
            // With the check: the differing runs this covers are stated.
            #[cfg(feature = "diagnostics")]
            if let Feed { follow, model: Some(model), .. } = self {
                follow.stated(a, b, event, model, start);
            }
        }
        (kept, None)
    }
}

/// No upload memory could be made for a range of the heap: it did not go
/// up (said once).
fn no_upload_memory() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::warn!("the fed graphics heap: no upload memory; a range did not go up (said once)"));
}

/// The fed heap `shadow` (`Shadow::fed`) is made: it is registered, and its
/// whole range goes up from title memory, with every lane's lock held (an
/// announcement is then either before it, and inside it, or after it, and
/// queued). Its upload memory is made first with no lock held
/// ([`Feed`]); the lock is then taken again, and if another fill came first
/// what was made is dropped with the lock let go. False if no upload memory
/// could be had for it (the heap is then not fed), or if another fill came
/// first.
pub(crate) fn fill(shadow: &Arc<Shadow>) -> bool {
    let (start, len) = shadow.span();
    let (start, end) = (start as usize, (start + len) as usize);
    let mut made: Option<Made> = None;
    loop {
        let mut held = hold_all(used());
        let feed = &mut *held[0];
        if feed.heap.is_some() {
            drop(held);
            drop(made);
            return false;
        }
        #[cfg(feature = "diagnostics")]
        if check_on() {
            feed.model = Some(vec![0; end - start]);
        }
        if let Err(want) = feed.queue(start, start, end, &mut FromStaging(&mut made), None) {
            #[cfg(feature = "diagnostics")]
            {
                feed.model = None;
            }
            drop(held);
            drop(made.take());
            match want.make() {
                Some(m) => {
                    made = Some(m);
                    continue;
                }
                None => {
                    no_upload_memory();
                    return false;
                }
            }
        }
        #[cfg(feature = "diagnostics")]
        if check_on() {
            tracing::debug!(
                "the fed graphics heap's check (LEONIDA_HEAP_CHECK=1): title memory against what went up, at each flip and at \
                 each list's submission over the ranges its binds read"
            );
        }
        feed.heap = Some(Heap {
            #[cfg(feature = "diagnostics")]
            start,
            #[cfg(feature = "diagnostics")]
            end,
            shadow: shadow.clone(),
        });
        // (Before the range: a caller that finds the range finds the copy.)
        let _ = FED.set(shadow.clone());
        RANGE[0].store(start as u64, Ordering::Release);
        RANGE[1].store(end as u64, Ordering::Release);
        drop(held);
        drop(made);
        tracing::info!(
            "the title's graphics heap {start:#x}+{len:#x}: one buffer in the card's memory, fed from title memory at the \
             title's announcements through the copy queue; nothing compared, nothing fetched back, no guards"
        );
        return true;
    }
}

/// The fed heap, if it holds title memory `[start, start + len)`: another
/// title buffer inside the heap's shares its copy. Lock-free via [`FED`] and
/// [`RANGE`] (set once in [`fill`] before [`RANGE`] is published).
pub(crate) fn holding(start: u64, len: u64) -> Option<Arc<Shadow>> {
    holds(start, len).then(|| FED.get().cloned()).flatten()
}

/// Whether title memory `[at, at + len)` lies in the fed heap (two loads).
pub(crate) fn holds(at: u64, len: u64) -> bool {
    let end = RANGE[1].load(Ordering::Acquire);
    end != 0 && at >= RANGE[0].load(Ordering::Acquire) && at.saturating_add(len) <= end
}

/// The fed heap's copy once its card buffer is made, with no lock: it is
/// made once and never let go (the feed holds it for the run), so what
/// is made on its buffer or answers with it needs no count of its own.
static FED: OnceLock<Arc<Shadow>> = OnceLock::new();

/// [`FED`], if title memory `[at, at + len)` lies in the fed heap.
pub(crate) fn copy_holding(at: u64, len: u64) -> Option<&'static Arc<Shadow>> {
    if !holds(at, len) {
        return None;
    }
    FED.get()
}

/// The card buffer, with the title range it is of (start, bytes), once it
/// is made. Lock-free: `fill` initializes [`FED`] and `RANGE[0]` before
/// releasing `RANGE[1]`.
pub(crate) fn card_buffer() -> Option<(ID3D12Resource, u64, u64)> {
    let end = RANGE[1].load(Ordering::Acquire);
    if end == 0 {
        return None;
    }
    let start = RANGE[0].load(Ordering::Acquire);
    let fed = FED.get()?;
    Some((fed.buffer.clone(), start, end - start))
}

const OUTSIDE_INLINE: usize = 4;

/// Stack-first storage for the disjoint pieces returned by [`outside`].
/// `cards_own` holds only frame heaps 4 and 5 (typically 2–4 ranges), so
/// announcements never heap-allocate under their lane's lock.
struct OutsidePieces {
    inline: [(usize, usize); OUTSIDE_INLINE],
    inline_len: usize,
    spilled: Vec<(usize, usize)>,
}

impl OutsidePieces {
    #[inline]
    fn new() -> Self {
        Self { inline: [(0, 0); OUTSIDE_INLINE], inline_len: 0, spilled: Vec::new() }
    }

    #[inline]
    fn push(&mut self, piece: (usize, usize)) {
        if self.inline_len < OUTSIDE_INLINE {
            self.inline[self.inline_len] = piece;
            self.inline_len += 1;
        } else {
            self.spilled.push(piece);
        }
    }

    #[cfg(any(feature = "diagnostics", test))]
    fn iter(&self) -> impl Iterator<Item = &(usize, usize)> {
        self.inline[..self.inline_len].iter().chain(self.spilled.iter())
    }
}

struct OutsideIntoIter {
    inline: [(usize, usize); OUTSIDE_INLINE],
    inline_idx: usize,
    inline_len: usize,
    spilled: std::vec::IntoIter<(usize, usize)>,
}

impl Iterator for OutsideIntoIter {
    type Item = (usize, usize);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.inline_idx < self.inline_len {
            let item = self.inline[self.inline_idx];
            self.inline_idx += 1;
            Some(item)
        } else {
            self.spilled.next()
        }
    }
}

impl IntoIterator for OutsidePieces {
    type Item = (usize, usize);
    type IntoIter = OutsideIntoIter;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        OutsideIntoIter {
            inline: self.inline,
            inline_idx: 0,
            inline_len: self.inline_len,
            spilled: self.spilled.into_iter(),
        }
    }
}

/// `[from, to)` without the ranges in `skip` (sorted and apart), in order.
fn outside(from: usize, to: usize, skip: &[(usize, usize)]) -> OutsidePieces {
    let mut out = OutsidePieces::new();
    if from >= to {
        return out;
    }
    if skip.is_empty() || to <= skip[0].0 || from >= skip[skip.len() - 1].1 {
        out.push((from, to));
        return out;
    }
    let mut at = from;
    for &(a, b) in skip {
        if b <= at {
            continue;
        }
        if a >= to {
            break;
        }
        if a > at {
            out.push((at, a));
        }
        at = at.max(b);
        if at >= to {
            break;
        }
    }
    if at < to {
        out.push((at, to));
    }
    out
}

/// These bytes of title memory, `[address, address + len)`, are final now
/// (`event`: what the title's announcement was). Cut to the heap's range:
/// their copy into the card buffer is queued, with the bytes as they are
/// now, ahead of the next host submission; what lies in the card's own
/// ranges ([`cards_own`]) is refused (counted). Before the card buffer is
/// made they are dropped (counted): its first fill carries them. Called
/// from any title thread.
///
/// Where a range needs upload memory not yet made, the feed's lock is let
/// go while it is made ([`Feed`]) and the announcement goes on from that
/// range with the lock taken again, the ranges worked out again with the
/// card's own ranges as they are then. Each range's copy is queued under the
/// lock and its bytes are read after that, so a later copy of the same bytes
/// holds what every earlier announcement of them stated ([`Feed`]).
pub fn written(address: usize, len: usize, event: Event) {
    if len == 0 || !on() {
        return;
    }
    let end = address.saturating_add(len);
    // Outside the heap, once its range is known: no lock.
    let (start, stop) = (RANGE[0].load(Ordering::Acquire) as usize, RANGE[1].load(Ordering::Acquire) as usize);
    if stop != 0 && (address >= stop || end <= start) {
        return;
    }
    // Where the bytes not yet queued begin, and upload memory made for the
    // range there.
    let mut at = address;
    let mut made: Option<Made> = None;
    let mut taking = Taking::new();
    let mine = my_lane();
    // Whether this announcement is counted among those refused in part.
    let mut refused = false;
    loop {
        let mut feed = lane(mine);
        let held = timed().then(std::time::Instant::now);
        // As it is under the lock: not made yet, and then this range is in
        // the first fill; or made, and then this copy is numbered behind it.
        let (start, stop) = (RANGE[0].load(Ordering::Acquire) as usize, RANGE[1].load(Ordering::Acquire) as usize);
        if stop == 0 {
            drop(feed);
            drop(made);
            count(DROPPED, 1);
            count(DROPPED + 1, len as u64);
            return;
        }
        let (from, to) = (at.max(start), end.min(stop));
        // The range that wants upload memory, and where it begins.
        let mut wanted: Option<(Want, usize)> = None;
        if from < to {
            let later = (!take_locked()).then_some(&mut taking);
            let kept;
            (kept, wanted) = feed.announce(start, (from, to), event, &mut FromStaging(&mut made), later);
            // The card's own bytes passed over in this section.
            let passed = wanted.as_ref().map_or(to, |w| w.1) - from;
            if kept < passed {
                if !refused {
                    count(REFUSED, 1);
                    refused = true;
                }
                count(REFUSED + 1, (passed - kept) as u64);
            }
        }
        drop(feed);
        if let Some(held) = held {
            count(HELD_NS, held.elapsed().as_nanos() as u64);
        }
        taking.now();
        // Made for a range that came out otherwise: dropped unlocked.
        drop(made.take());
        let Some((want, a)) = wanted else { return };
        match want.make() {
            Some(m) => made = Some(m),
            None => {
                no_upload_memory();
                return;
            }
        }
        at = a;
    }
}

/// The layer itself wrote title memory `[at, at + len)` on the CPU (a value
/// a title list writes when it has run, what a card wrote put back, a title
/// copy carried out in memory: `crate::watch::our_write`,
/// `crate::queue::Written`): what of it lies in the fed heap goes up to the
/// card buffer as an announcement does, since title memory is the truth of
/// every byte the CPU writes there.
pub(crate) fn layer_wrote(at: usize, len: usize) {
    let (start, end) = (RANGE[0].load(Ordering::Acquire) as usize, RANGE[1].load(Ordering::Acquire) as usize);
    // Before the range is known the heap may be going up ([`fill`]), these
    // bytes read already: [`written`] asks again once the fill is over.
    if end == 0 || (at < end && at.saturating_add(len) > start) {
        written(at, len, Event::Layer);
    }
}

/// The set of title address ranges `[from, to)` the card alone writes (the
/// title's frame heaps 4 and 5) is now `ranges`: what an announcement holds
/// there is refused ([`written`]). The hooks tell it at each frame flip.
pub fn cards_own(ranges: &[(usize, usize)]) {
    tell_own(used(), ranges);
}

/// [`cards_own`] on `lanes`, each of them: whichever an announcement comes on.
fn tell_own<B>(lanes: &[Lane<B>], ranges: &[(usize, usize)]) {
    let mut own: Vec<(usize, usize)> = ranges.iter().copied().filter(|&(a, b)| a < b).collect();
    own.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(own.len());
    for (a, b) in own {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    for lane in lanes {
        hold(lane).cards_own.clone_from(&joined);
    }
}

/// The heap's named parts are now `named` (the title's frame heaps' buffers
/// and pools, as the hooks know them): the check reports the bytes that
/// differ by them. The hooks tell it at each frame flip.
pub fn regions(named: &[Region]) {
    #[cfg(feature = "diagnostics")]
    if check_on() {
        let mut feed = feed();
        if feed.regions.len() != named.len() || feed.regions.iter().zip(named).any(|(a, b)| (a.from, a.to) != (b.from, b.to)) {
            feed.regions = named.to_vec();
        }
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = named;
}

/// The title's frame heaps flipped (after the flip's own [`written`]
/// calls): with the check, title memory is compared with what went up, the
/// flip is counted ([`FLIPS`]), and the differing ranges of lists' reads
/// that are followed far enough are settled ([`Follow::flipped`]).
pub fn flipped() {
    #[cfg(feature = "diagnostics")]
    crate::passrec::flip();
    #[cfg(feature = "diagnostics")]
    if check_on() && on() {
        check();
        let flips = FLIPS.fetch_add(1, Ordering::Relaxed) + 1;
        let lines = feed().follow.flipped(flips);
        for line in lines {
            tracing::debug!("{line}");
        }
    }
}

/// The check's counts since the last report: flips checked, bytes that
/// differed, the 4 KiB pages they lay in, and of the bytes those in the
/// card's own ranges.
#[cfg(feature = "diagnostics")]
static CHECKED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// At a flip, with the check: title memory over the heap's range but the
/// transient pool against the model, under the feed's lock (no announcement
/// changes either meanwhile). One line when something differs: the bytes,
/// the 4 KiB pages they lie in, those in the card's own ranges, and the
/// first sixteen differing bytes with what went up and what is there now.
#[cfg(feature = "diagnostics")]
fn check() {
    const CHUNK: usize = 1 << 20;
    let feed = feed();
    let (Some(heap), Some(model)) = (&feed.heap, &feed.model) else { return };
    let transient = (TRANSIENT[0].load(Ordering::Relaxed) as usize, TRANSIENT[1].load(Ordering::Relaxed) as usize);
    // Not before the transient pool is known: its pages would be compared.
    if transient.0 >= transient.1 {
        return;
    }
    let skip = [transient];
    // The bytes that differ, by named part; the last count is of those in
    // none.
    let mut by_part = vec![0u64; feed.regions.len() + 1];
    let own = |at: usize| {
        let i = feed.cards_own.partition_point(|&(_, b)| b <= at);
        feed.cards_own.get(i).is_some_and(|&(a, _)| a <= at)
    };
    let mut now = vec![0u8; CHUNK];
    let (mut bytes, mut pages, mut in_own, mut unread) = (0u64, 0u64, 0u64, 0u64);
    let mut last_page = usize::MAX;
    // The first differing bytes: the address, what went up, what title
    // memory holds.
    let mut first: Vec<(usize, u8, u8)> = Vec::new();
    for (a, b) in outside(heap.start, heap.end, &skip) {
        let mut at = a;
        while at < b {
            let n = (b - at).min(CHUNK);
            let now = &mut now[..n];
            if !crate::safecopy::copy_known(at as *const u8, now.as_mut_ptr(), n) && !crate::host::read_title(at as *const u8, now) {
                unread += n as u64;
                at += n;
                continue;
            }
            let was = &model[at - heap.start..at - heap.start + n];
            if now != was {
                for (i, (&is, &went)) in now.iter().zip(was).enumerate().filter(|(_, (x, y))| x != y) {
                    let address = at + i;
                    bytes += 1;
                    if address >> 12 != last_page {
                        last_page = address >> 12;
                        pages += 1;
                    }
                    in_own += u64::from(own(address));
                    let part = feed.regions.iter().position(|r| (r.from..r.to).contains(&address));
                    by_part[part.unwrap_or(feed.regions.len())] += 1;
                    if first.len() < 16 {
                        first.push((address, went, is));
                    }
                }
            }
            at += n;
        }
    }
    let parts: Vec<String> = by_part
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .map(|(i, n)| format!("{} {n}", feed.regions.get(i).map_or("elsewhere in the heap", |r| r.name)))
        .collect();
    drop(feed);
    for (c, v) in CHECKED.iter().zip([1, bytes, pages, in_own]) {
        c.fetch_add(v, Ordering::Relaxed);
    }
    if bytes > 0 || unread > 0 {
        let first: Vec<String> = first.iter().map(|(a, went, is)| format!("{a:#x} {went:02x}>{is:02x}")).collect();
        tracing::debug!(
            "the fed graphics heap at the flip: {bytes} bytes of title memory differ from what went up, in {pages} pages \
             of 4 KiB, {in_own} of them in the card's own ranges; by part: {}; the first (address, the byte that went \
             up > the byte there now) {}; {unread} bytes could not be read",
            parts.join(", "),
            first.join(", ")
        );
    }
}

/// The frame heaps' flips since the check began ([`flipped`]): the clock
/// the check measures lists and announcements by. The title records the
/// lists of frame k between the flip that begins k and the next one, and
/// states frame k's frame-heap bytes final at its write-back job (after
/// the first flip) and at the next flip's ranges.
#[cfg(feature = "diagnostics")]
static FLIPS: AtomicU64 = AtomicU64::new(0);

/// A program whose bind asked for a range: its stage and the first 8 bytes
/// of its hash, as other lines print programs.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Program {
    stage: &'static str,
    hash: u64,
}

#[cfg(feature = "diagnostics")]
fn program_words(program: Option<Program>) -> String {
    match program {
        Some(p) => format!("{} {:016x}", p.stage, p.hash),
        None => "no program (a bind outside a stage's roots and tables)".to_owned(),
    }
}

#[cfg(feature = "diagnostics")]
thread_local! {
    /// With the check: the program whose stage this thread binds
    /// ([`Binding`]).
    static PROGRAM: std::cell::Cell<Option<Program>> = const { std::cell::Cell::new(None) };
    /// With the check: the submission this thread prepares: its host
    /// queue ([`Submitting`], `usize::MAX` none), and whether its lists are
    /// a part a queue held behind a wait and released ([`Released`]).
    static SUBMITTING: std::cell::Cell<(usize, bool)> = const { std::cell::Cell::new((usize::MAX, false)) };
}

/// With the check, while a stage of a draw or dispatch is bound
/// (`crate::draw`, `State::bind`): the asks of the fed heap this thread
/// makes meanwhile are that stage's program's. Nothing without the check.
#[cfg(feature = "diagnostics")]
#[must_use]
pub(crate) struct Binding(Option<Option<Program>>);

#[cfg(feature = "diagnostics")]
impl Binding {
    /// The stage `stage` of the program whose hash is `hash` (as logged).
    pub(crate) fn stage(stage: &'static str, hash: &str) -> Binding {
        if !check_on() {
            return Binding(None);
        }
        let hash = hash.get(..16).and_then(|h| u64::from_str_radix(h, 16).ok()).unwrap_or(0);
        Binding(Some(PROGRAM.replace(Some(Program { stage, hash }))))
    }
}

#[cfg(feature = "diagnostics")]
impl Drop for Binding {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            PROGRAM.set(before);
        }
    }
}

/// With the check, while `Host::submit` prepares a submission on this
/// thread: the host queue its lists go to (`crate::queues`).
#[cfg(feature = "diagnostics")]
#[must_use]
pub(crate) struct Submitting(Option<usize>);

#[cfg(feature = "diagnostics")]
impl Submitting {
    pub(crate) fn to(queue: usize) -> Submitting {
        if !check_on() {
            return Submitting(None);
        }
        let (before, held) = SUBMITTING.get();
        SUBMITTING.set((queue, held));
        Submitting(Some(before))
    }
}

#[cfg(feature = "diagnostics")]
impl Drop for Submitting {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            SUBMITTING.set((before, SUBMITTING.get().1));
        }
    }
}

/// With the check, while a part a queue held behind a wait is submitted
/// (`crate::queue::release_held`): its lists are such a part.
#[cfg(feature = "diagnostics")]
#[must_use]
pub(crate) struct Released(Option<bool>);

#[cfg(feature = "diagnostics")]
impl Released {
    pub(crate) fn part() -> Released {
        if !check_on() {
            return Released(None);
        }
        let (queue, before) = SUBMITTING.get();
        SUBMITTING.set((queue, true));
        Released(Some(before))
    }
}

#[cfg(feature = "diagnostics")]
impl Drop for Released {
    fn drop(&mut self) {
        if let Some(before) = self.0.take() {
            SUBMITTING.set((SUBMITTING.get().0, before));
        }
    }
}

/// Who asked for a range: the bind's kind (`crate::askwhy`), and the
/// program whose bind it was.
#[cfg(feature = "diagnostics")]
type Asker = (&'static str, Option<Program>);

/// With the check: the ranges of the fed heap a list's binds read (each
/// ask of the fed heap's copy, `Shadow::refresh`), each once, compared with
/// the model at the list's submission ([`Reads::check`]). Left out: asks
/// that declare no size, asks of what the card writes (unordered views, a
/// copy's destination), asks spanning a whole copy, and asks of more than
/// [`reads::WIDEST`] bytes (a view of a pool, a frame heap or the heap
/// itself that its stage reads a part of by an index: most of it is other
/// lists' memory, some still being written), each counted. A range asked
/// for twice in a list is its first asker's.
#[cfg(feature = "diagnostics")]
#[derive(Default)]
pub(crate) struct Reads {
    /// The first address, the bytes, and who asked.
    ranges: Vec<(u64, u64, Asker)>,
    seen: std::collections::HashSet<(u64, u64)>,
    /// [`FLIPS`] when the first range was noted: the frame the list's
    /// binds were recorded in.
    recorded: u64,
}

/// The reads' counts since the last report: ranges compared and their
/// bytes; ranges that differed, their differing bytes, and of the ranges
/// those in the transient pool; asks left out for no size, for their kind;
/// ranges cut for the card's own memory; ranges that could not be read;
/// asks left out for their width.
#[cfg(feature = "diagnostics")]
static READS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
#[cfg(feature = "diagnostics")]
mod reads {
    pub(super) const RANGES: usize = 0;
    pub(super) const BYTES: usize = 1;
    pub(super) const DIFFER: usize = 2;
    pub(super) const DIFFER_BYTES: usize = 3;
    pub(super) const DIFFER_TRANSIENT: usize = 4;
    pub(super) const NO_SIZE: usize = 5;
    pub(super) const KIND: usize = 6;
    pub(super) const OWN: usize = 7;
    pub(super) const UNREAD: usize = 8;
    pub(super) const WIDE: usize = 9;
    /// The bytes of the widest ask compared.
    pub(super) const WIDEST: u64 = 1 << 20;
    /// The differing ranges said in full between two reports, at most:
    /// this many for each part of the heap, none of them said before (the
    /// ranges of a run's start do not use up the world's).
    pub(super) const SAID_MOST: u32 = 8;
    /// And in a whole run, at most: each differing range is looked for
    /// among those said.
    pub(super) const SAID_IN_ALL: usize = 1024;
    /// The readers the report names, the most differing ranges first.
    pub(super) const READERS_SAID: usize = 16;
}

/// The list being submitted, for the check ([`Reads::check`]): its host
/// queue (`usize::MAX`: not known), whether it is a part a queue held and
/// released, its submission's number (`crate::host::started`), and
/// [`FLIPS`] when its binds were recorded.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
struct Sent {
    queue: usize,
    held: bool,
    number: u64,
    recorded: u64,
}

/// A reader of a differing range in the tally: who asked, the heap's part,
/// the host queue, whether the list was a released part, and whether it was
/// submitted after a flip that followed the recording of its binds.
#[cfg(feature = "diagnostics")]
type ReaderKey = (Asker, &'static str, usize, bool, bool);

/// The differing ranges and their differing bytes since the last report, by
/// reader.
#[cfg(feature = "diagnostics")]
static READS_BY: Mutex<Vec<(ReaderKey, (u64, u64))>> = Mutex::new(Vec::new());

/// The differing ranges said in full so far (their first address and
/// bytes), and how many of each part of the heap since the last report
/// ([`reads::SAID_MOST`]).
#[cfg(feature = "diagnostics")]
type Said = (Vec<(usize, usize)>, Vec<(&'static str, u32)>);
#[cfg(feature = "diagnostics")]
static READS_SAID: Mutex<Said> = Mutex::new((Vec::new(), Vec::new()));

/// Whether the differing range `[a, b)` in `part` is to be said in full:
/// not said before, and its part's count not full.
#[cfg(feature = "diagnostics")]
fn say(a: usize, b: usize, part: &'static str) -> bool {
    let mut said = READS_SAID.lock().unwrap_or_else(|e| e.into_inner());
    let (ranges, parts) = &mut *said;
    if ranges.len() >= reads::SAID_IN_ALL || ranges.contains(&(a, b - a)) {
        return false;
    }
    let at = match parts.iter().position(|(p, _)| *p == part) {
        Some(at) => at,
        None => {
            parts.push((part, 0));
            parts.len() - 1
        }
    };
    if parts[at].1 >= reads::SAID_MOST {
        return false;
    }
    parts[at].1 += 1;
    ranges.push((a, b - a));
    true
}

#[cfg(feature = "diagnostics")]
impl Reads {
    /// A bind asks for `len` bytes at title address `address` of the fed
    /// heap (cut to the heap's end), by `ask`, for the program this thread
    /// binds ([`Binding`]).
    pub(crate) fn note(&mut self, address: u64, len: u64, ask: crate::askwhy::Ask) {
        use crate::askwhy::Who;
        if matches!(ask.who(), Who::RootUav | Who::TableUav | Who::CopyDest | Who::HeapViews | Who::RtWhole) {
            READS[reads::KIND].fetch_add(1, Ordering::Relaxed);
            return;
        }
        let Some(declared) = ask.declared() else {
            READS[reads::NO_SIZE].fetch_add(1, Ordering::Relaxed);
            return;
        };
        let len = len.min(declared);
        if len > reads::WIDEST {
            READS[reads::WIDE].fetch_add(1, Ordering::Relaxed);
            return;
        }
        if len != 0 && self.seen.insert((address, len)) {
            if self.ranges.is_empty() {
                self.recorded = FLIPS.load(Ordering::Relaxed);
            }
            self.ranges.push((address, len, (ask.who_words(), PROGRAM.get())));
        }
    }

    /// At the list's submission, before the copies queued are sent: each
    /// range's bytes in title memory against the model, the submission
    /// as this thread prepares it ([`Submitting`], [`Released`]).
    pub(crate) fn check(&mut self) {
        if !self.ranges.is_empty() {
            let (queue, held) = SUBMITTING.get();
            compare(&self.ranges, Sent { queue, held, number: crate::host::started(), recorded: self.recorded });
        }
        self.ranges.clear();
        self.seen.clear();
    }

    /// At the list's reset.
    pub(crate) fn reuse(&mut self) {
        use crate::host::Reuse;
        self.ranges.reuse();
        self.seen.reuse();
    }
}

/// Differing bytes less than this far apart are one run.
#[cfg(feature = "diagnostics")]
const RUN_GAP: usize = 16;
/// The runs of a differing range said and followed, at most: its first.
#[cfg(feature = "diagnostics")]
const RUNS: usize = 8;
/// The bytes of title memory kept from a run's start at the submission,
/// against which an announcement's are held ([`Stated::same`]).
#[cfg(feature = "diagnostics")]
const SAMPLE: usize = 16;
/// The flips after a submission over which its differing ranges are
/// followed: as many as a frame heap has buffers at most, so a range of a
/// frame heap is not followed into its buffer's next frame.
#[cfg(feature = "diagnostics")]
const FOLLOW_FLIPS: u64 = 3;
/// The differing ranges followed at once, at most; more are counted.
#[cfg(feature = "diagnostics")]
const FOLLOW_MOST: usize = 4096;

/// An announcement ([`written`]) that covered the first byte of a run of
/// differing bytes after the list's submission.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
struct Stated {
    event: Event,
    /// Whether the list's flight had landed (`crate::host::finished`).
    landed: bool,
    /// Flips between the submission and the announcement.
    flips: u64,
    /// Whether the announcement carried, from the run's start, the bytes
    /// title memory held at the submission: the bytes the list was sent
    /// beside are the ones the title stated final then.
    same: bool,
}

/// A run of differing bytes of a followed range: title memory `[from, to)`,
/// the first [`SAMPLE`] bytes from `from` at the submission (`n` of them),
/// and the first announcement that covered `from`.
#[cfg(feature = "diagnostics")]
struct Run {
    from: usize,
    to: usize,
    now: [u8; SAMPLE],
    n: u8,
    stated: Option<Stated>,
}

/// A differing range of a list's reads, followed from the list's
/// submission until each of its runs is stated or [`FOLLOW_FLIPS`] flips
/// have passed.
#[cfg(feature = "diagnostics")]
struct Followed {
    /// Its number in the lines.
    id: u64,
    /// Whether the range was said in full: its outcome is said too.
    said: bool,
    /// Title memory `[at, at + len)`, in the heap's part `part`.
    at: usize,
    len: usize,
    part: &'static str,
    asker: Asker,
    sent: Sent,
    /// [`FLIPS`] at the submission.
    flip: u64,
    runs: Vec<Run>,
    /// The range's runs beyond those followed.
    more: u32,
}

#[cfg(feature = "diagnostics")]
impl Followed {
    /// The line said when a range said in full is settled.
    fn line(&self) -> String {
        let stated = self.runs.iter().filter(|r| r.stated.is_some()).count();
        let runs: Vec<String> = self
            .runs
            .iter()
            .map(|r| {
                let place = format!("+{:#x} ({} bytes)", r.from - self.at, r.to - r.from);
                match r.stated {
                    None => format!("{place}: not stated"),
                    Some(s) => format!(
                        "{place}: {} {} {} flips after the submission, {} bytes",
                        s.event.words(),
                        if s.landed { "after its flight landed," } else { "before its flight landed," },
                        s.flips,
                        if s.same { "the same" } else { "other" },
                    ),
                }
            })
            .collect();
        format!(
            "the fed graphics heap's range {} ({:#x} bytes at {:#x} in {}, read by a {} of {}, submission {}) followed to the \
             title's statements: {stated} of its first {} runs of differing bytes (of {}) stated by the flip {FOLLOW_FLIPS} \
             after the submission: {}",
            self.id,
            self.len,
            self.at,
            self.part,
            self.asker.0,
            program_words(self.asker.1),
            self.sent.number,
            self.runs.len(),
            self.runs.len() + self.more as usize,
            runs.join(", "),
        )
    }
}

/// The outcome of a settled range, by its first run: stated before the
/// list's flight landed (the same bytes, other bytes), after it landed and
/// before the next flip (same, other), by flip [`FOLLOW_FLIPS`] (same,
/// other), or not by then.
#[cfg(feature = "diagnostics")]
const OUTCOMES: usize = 7;

#[cfg(feature = "diagnostics")]
fn outcome(stated: Option<Stated>) -> usize {
    match stated {
        Some(s) if !s.landed => usize::from(!s.same),
        Some(s) if s.flips == 0 => 2 + usize::from(!s.same),
        Some(s) => 4 + usize::from(!s.same),
        None => 6,
    }
}

/// The ranges settled since the last report, by the heap's part, whether
/// the list was submitted after a flip that followed its recording, and
/// whether it was a released part ([`outcome`]); and the differing ranges
/// not followed ([`FOLLOW_MOST`]).
#[cfg(feature = "diagnostics")]
type OutcomeKey = (&'static str, bool, bool);
#[cfg(feature = "diagnostics")]
static SETTLED: Mutex<Vec<(OutcomeKey, [u64; OUTCOMES])>> = Mutex::new(Vec::new());
#[cfg(feature = "diagnostics")]
static UNFOLLOWED: AtomicU64 = AtomicU64::new(0);

/// The differing ranges being followed, under the feed's lock: a range is
/// added at its list's submission ([`compare`]), every announcement queued
/// marks the runs whose first byte it covers ([`Follow::stated`]), and at
/// each flip the ranges whose runs are all stated, or whose
/// [`FOLLOW_FLIPS`] flips have passed, are settled ([`Follow::flipped`]).
#[cfg(feature = "diagnostics")]
struct Follow {
    ranges: Vec<Followed>,
    /// Each followed run's first byte, its range's place in `ranges` and
    /// its place in that range's runs; sorted by the first byte when
    /// `sorted`.
    index: Vec<(usize, u32, u8)>,
    sorted: bool,
    next: u64,
}

#[cfg(feature = "diagnostics")]
impl Follow {
    const fn new() -> Follow {
        Follow { ranges: Vec::new(), index: Vec::new(), sorted: true, next: 0 }
    }

    /// A differing range `[at, at + now.len())` of a list's reads at its
    /// submission: `runs` its first runs of differing bytes (offsets from
    /// `at`), `more` the others, `now` title memory over it. Its number,
    /// unless [`FOLLOW_MOST`] are followed already.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        at: usize,
        now: &[u8],
        part: &'static str,
        asker: Asker,
        sent: Sent,
        runs: &[(usize, usize)],
        more: u32,
        said: bool,
    ) -> Option<u64> {
        if self.ranges.len() >= FOLLOW_MOST {
            UNFOLLOWED.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let id = self.next;
        self.next += 1;
        let place = self.ranges.len() as u32;
        let index = &mut self.index;
        let runs = runs
            .iter()
            .enumerate()
            .map(|(k, &(from, to))| {
                let n = SAMPLE.min(now.len() - from);
                let mut sample = [0; SAMPLE];
                sample[..n].copy_from_slice(&now[from..from + n]);
                index.push((at + from, place, k as u8));
                Run { from: at + from, to: at + to, now: sample, n: n as u8, stated: None }
            })
            .collect();
        self.sorted = false;
        self.ranges.push(Followed {
            id,
            said,
            at,
            len: now.len(),
            part,
            asker,
            sent,
            flip: FLIPS.load(Ordering::Relaxed),
            runs,
            more,
        });
        Some(id)
    }

    /// An announcement `event` of `[from, to)` was queued, its bytes now in
    /// `model` (the heap's from `start`): each followed run whose first
    /// byte it covers and that nothing stated yet is stated by it.
    fn stated(&mut self, from: usize, to: usize, event: Event, model: &[u8], start: usize) {
        if self.index.is_empty() {
            return;
        }
        if !self.sorted {
            self.index.sort_unstable_by_key(|r| r.0);
            self.sorted = true;
        }
        let Follow { ranges, index, .. } = self;
        let (flips, finished) = (FLIPS.load(Ordering::Relaxed), crate::host::finished());
        let first = index.partition_point(|r| r.0 < from);
        for &(at, place, k) in index[first..].iter().take_while(|r| r.0 < to) {
            let range = &mut ranges[place as usize];
            let run = &mut range.runs[usize::from(k)];
            if run.stated.is_some() {
                continue;
            }
            let n = usize::from(run.n).min(to - at);
            run.stated = Some(Stated {
                event,
                landed: finished >= range.sent.number,
                flips: flips.saturating_sub(range.flip),
                same: model[at - start..at - start + n] == run.now[..n],
            });
        }
    }

    /// Flip `now` ([`FLIPS`]): the ranges whose runs are all stated, or
    /// whose [`FOLLOW_FLIPS`] flips have passed, are settled and counted;
    /// the lines of those said in full come back.
    fn flipped(&mut self, now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        let before = self.ranges.len();
        let mut settled = SETTLED.lock().unwrap_or_else(|e| e.into_inner());
        self.ranges.retain(|r| {
            if now < r.flip + FOLLOW_FLIPS && r.runs.iter().any(|run| run.stated.is_none()) {
                return true;
            }
            let key = (r.part, r.flip > r.sent.recorded, r.sent.held);
            let at = match settled.iter().position(|(k, _)| *k == key) {
                Some(at) => at,
                None => {
                    settled.push((key, [0; OUTCOMES]));
                    settled.len() - 1
                }
            };
            settled[at].1[outcome(r.runs.first().and_then(|run| run.stated))] += 1;
            if r.said {
                lines.push(r.line());
            }
            false
        });
        if self.ranges.len() != before {
            self.index.clear();
            for (place, r) in self.ranges.iter().enumerate() {
                for (k, run) in r.runs.iter().enumerate() {
                    self.index.push((run.from, place as u32, k as u8));
                }
            }
            self.sorted = false;
        }
        lines
    }
}

/// The ranges a list being submitted reads in the fed heap (the first
/// address, the bytes, who asked), outside the card's own: title memory now
/// against the model, under the feed's lock (every announcement so far is
/// in the model, and its copy goes ahead of the submission). A range that
/// differs is counted by its reader ([`ReaderKey`]), followed ([`Follow`]),
/// and the first [`reads::SAID_MOST`] apart ones of each part since the
/// last report are said with
/// the list's submission, the runs of differing bytes, and sixteen bytes of
/// both from the first that differs.
#[cfg(feature = "diagnostics")]
fn compare(ranges: &[(u64, u64, Asker)], sent: Sent) {
    let add = |at: usize, n: u64| {
        READS[at].fetch_add(n, Ordering::Relaxed);
    };
    let mut feed = feed();
    let Feed { heap, model, follow, cards_own, regions, .. } = &mut *feed;
    let (Some(heap), Some(model)) = (heap.as_ref(), model.as_ref()) else { return };
    let transient = (TRANSIENT[0].load(Ordering::Relaxed) as usize, TRANSIENT[1].load(Ordering::Relaxed) as usize);
    let late = FLIPS.load(Ordering::Relaxed).saturating_sub(sent.recorded);
    let mut now: Vec<u8> = Vec::new();
    for &(address, len, asker) in ranges {
        let (from, to) = ((address as usize).max(heap.start), (address.saturating_add(len) as usize).min(heap.end));
        if from >= to {
            continue;
        }
        let pieces = outside(from, to, cards_own.as_slice());
        if pieces.iter().map(|&(a, b)| b - a).sum::<usize>() < to - from {
            add(reads::OWN, 1);
        }
        for (a, b) in pieces {
            now.resize(b - a, 0);
            if !crate::safecopy::copy_known(a as *const u8, now.as_mut_ptr(), b - a) && !crate::host::read_title(a as *const u8, &mut now) {
                add(reads::UNREAD, 1);
                continue;
            }
            add(reads::RANGES, 1);
            add(reads::BYTES, (b - a) as u64);
            let went = &model[a - heap.start..b - heap.start];
            if now.as_slice() == went {
                continue;
            }
            // The differing bytes, and their runs (offsets from `a`): the
            // first [`RUNS`] kept, the others counted.
            let mut runs: Vec<(usize, usize)> = Vec::new();
            let (mut differing, mut more, mut end, mut kept) = (0u64, 0u32, None::<usize>, false);
            for (i, _) in now.iter().zip(went).enumerate().filter(|(_, (x, y))| x != y) {
                differing += 1;
                if end.is_some_and(|e| i < e + RUN_GAP) {
                    if kept && let Some(run) = runs.last_mut() {
                        run.1 = i + 1;
                    }
                } else {
                    kept = runs.len() < RUNS;
                    if kept {
                        runs.push((i, i + 1));
                    } else {
                        more += 1;
                    }
                }
                end = Some(i + 1);
            }
            let first = runs.first().map_or(0, |r| r.0);
            let in_transient = (transient.0..transient.1).contains(&a);
            let part = if in_transient {
                "the transient pool"
            } else {
                regions.iter().find(|r| (r.from..r.to).contains(&a)).map_or("elsewhere in the heap", |r| r.name)
            };
            add(reads::DIFFER, 1);
            add(reads::DIFFER_BYTES, differing);
            add(reads::DIFFER_TRANSIENT, u64::from(in_transient));
            {
                let key = (asker, part, sent.queue, sent.held, late > 0);
                let mut by = READS_BY.lock().unwrap_or_else(|e| e.into_inner());
                match by.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, n)) => {
                        n.0 += 1;
                        n.1 += differing;
                    }
                    None => by.push((key, (1, differing))),
                }
            }
            let said = say(a, b, part);
            let id = follow.add(a, &now, part, asker, sent, &runs, more, said);
            if said {
                let hex = |bytes: &[u8]| bytes[first..bytes.len().min(first + 16)].iter().map(|b| format!("{b:02x}")).collect::<String>();
                let places: Vec<String> = runs.iter().map(|&(x, y)| format!("+{x:#x} ({} bytes)", y - x)).collect();
                tracing::warn!(
                    "the fed graphics heap at a list's submission (frame {}, submission {} to the {} queue{}, {late} flips after \
                     its binds were recorded): the {:#x} bytes at {a:#x} in {part} that a {} of {} reads differ from what \
                     went up in {differing} bytes, in {} runs (bytes under {RUN_GAP} apart are one run), the first {}; at \
                     +{first:#x}: went up {}, there now {}; the ask was {len:#x} bytes at {address:#x}; {}",
                    crate::frame::current(),
                    sent.number,
                    queue_words(sent.queue),
                    if sent.held { ", a part held behind a wait and released" } else { "" },
                    b - a,
                    asker.0,
                    program_words(asker.1),
                    runs.len() + more as usize,
                    places.join(", "),
                    hex(went),
                    hex(&now),
                    match id {
                        Some(id) => format!("followed as range {id}"),
                        None => format!("not followed ({FOLLOW_MOST} are)"),
                    },
                );
            }
        }
    }
}

/// A host queue's name for the check's lines.
#[cfg(feature = "diagnostics")]
fn queue_words(queue: usize) -> &'static str {
    if queue == usize::MAX { "unknown" } else { crate::queues::name(queue) }
}

/// The diagnostics report's lines of the check ([`CHECKED`], [`READS`],
/// [`SETTLED`]), per frame.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if !check_on() {
        return;
    }
    let [flips, bytes, pages, own] = CHECKED.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    tracing::debug!(
        "the fed graphics heap's check per frame: {flips:.2} flips checked, {bytes:.0} bytes of title memory differing \
         from what went up, in {pages:.1} pages of 4 KiB, {own:.0} of the bytes in the card's own ranges"
    );
    let r = READS.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    let mut by = std::mem::take(&mut *READS_BY.lock().unwrap_or_else(|e| e.into_inner()));
    by.sort_unstable_by_key(|&(_, (ranges, _))| std::cmp::Reverse(ranges));
    let (named, rest) = by.split_at(by.len().min(reads::READERS_SAID));
    let mut readers: Vec<String> = named
        .iter()
        .map(|&(((who, program), part, queue, held, late), (ranges, bytes))| {
            format!(
                "a {who} of {} in {part}, {} queue{}{}: {ranges} ({bytes} bytes)",
                program_words(program),
                queue_words(queue),
                if held { ", released parts" } else { "" },
                if late { ", submitted after a flip since their recording" } else { "" },
            )
        })
        .collect();
    if !rest.is_empty() {
        readers.push(format!(
            "{} other readers: {} ({} bytes)",
            rest.len(),
            rest.iter().map(|(_, (n, _))| n).sum::<u64>(),
            rest.iter().map(|(_, (_, b))| b).sum::<u64>()
        ));
    }
    tracing::debug!(
        "the fed graphics heap's reads at lists' submissions per frame: {:.1} ranges ({:.2} MB) of binds compared with \
         what went up, {:.2} differing ({:.1} bytes), {:.2} of them in the transient pool; not compared: {:.1} asks with \
         no size, {:.1} of what the card writes or of a whole copy, {:.1} wider than {} bytes, {:.2} ranges cut for the \
         card's own memory, {:.2} not readable; differing since the last line, by reader (ranges, not per frame): [{}]; \
         said in full since the start {} (at most {} apart ones of each part between two lines)",
        r[reads::RANGES],
        r[reads::BYTES] / 1e6,
        r[reads::DIFFER],
        r[reads::DIFFER_BYTES],
        r[reads::DIFFER_TRANSIENT],
        r[reads::NO_SIZE],
        r[reads::KIND],
        r[reads::WIDE],
        reads::WIDEST,
        r[reads::OWN],
        r[reads::UNREAD],
        readers.join(", "),
        READS_SAID.lock().unwrap_or_else(|e| e.into_inner()).0.len(),
        reads::SAID_MOST,
    );
    READS_SAID.lock().unwrap_or_else(|e| e.into_inner()).1.clear();
    let settled = std::mem::take(&mut *SETTLED.lock().unwrap_or_else(|e| e.into_inner()));
    let settled: Vec<String> = settled
        .iter()
        .map(|&((part, late, held), n)| {
            format!(
                "{part}, lists submitted {}{}: before their flights landed {}/{}, after and before the next flip {}/{}, by \
                 flip {FOLLOW_FLIPS} {}/{}, not stated {}",
                if late { "after a flip since their recording" } else { "in the frame they were recorded in" },
                if held { ", released parts" } else { "" },
                n[0],
                n[1],
                n[2],
                n[3],
                n[4],
                n[5],
                n[6],
            )
        })
        .collect();
    tracing::debug!(
        "the fed graphics heap's differing ranges settled since the last line (ranges, not per frame), by the first \
         announcement after the submission that covered the first byte of their first run of differing bytes, the \
         same/other bytes as title memory held there at the submission: [{}]; {} differing ranges not followed",
        settled.join("; "),
        UNFOLLOWED.swap(0, Ordering::Relaxed),
    );
}

/// For the frame line, when the heap is fed: per frame, the copies queued
/// and their megabytes by [`Event`], the ranges refused and dropped, and
/// the microseconds announcements held the feed's lock. (What the copy
/// queue was sent, and the submissions put behind it: `crate::host`
/// `copy_line`.)
pub(crate) fn line(frames: f64) {
    let mut c: [u64; 2 * EVENTS + 6] = std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));
    for i in 0..lanes() {
        let counts = std::mem::replace(&mut lane(i).counts, [0; 2 * EVENTS]);
        for (sum, n) in c.iter_mut().zip(counts) {
            *sum += n;
        }
    }
    if !made() {
        return;
    }
    let n = |v: u64| v as f64 / frames;
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let e = |event: Event| (n(c[2 * event as usize]), mb(c[2 * event as usize + 1]));
    let [w, f, r, k, t, m, p, i, l] = [
        Event::WriteBack,
        Event::Flip,
        Event::TransientRelease,
        Event::TransientKick,
        Event::TransientRetired,
        Event::Material,
        Event::RecordPool,
        Event::InstanceLists,
        Event::Layer,
    ]
    .map(e);
    tracing::debug!(
        "the fed graphics heap per frame: copies queued (MB) at cache write-backs {:.1} ({:.2}), the frame heaps' flip \
         {:.1} ({:.2}), transient releases {:.1} ({:.2}), transient kicks {:.1} ({:.2}), retired transient pages still held at an \
         enqueue {:.1} ({:.2}), the material constants {:.1} \
         ({:.2}), the record pool {:.1} ({:.2}), views' instance lists {:.1} ({:.2}), writes of ours {:.1} ({:.2}); ranges refused in the card's own \
         memory {:.2} ({:.3} MB), dropped before \
         the card buffer was made {:.2} ({:.3} MB); the feed's lock held by announcements {:.0} microseconds; reads of \
         title memory that faulted {:.2}",
        w.0,
        w.1,
        f.0,
        f.1,
        r.0,
        r.1,
        k.0,
        k.1,
        t.0,
        t.1,
        m.0,
        m.1,
        p.0,
        p.1,
        i.0,
        i.1,
        l.0,
        l.1,
        n(c[REFUSED]),
        mb(c[REFUSED + 1]),
        n(c[DROPPED]),
        mb(c[DROPPED + 1]),
        n(c[HELD_NS]) / 1e3,
        n(c[FAULTED]),
    );
    sent_line(frames, c[HELD_NS]);
    drain_line(frames);
    lie_line(frames);
}

/// How the copies of the sends since the last line lie in the card buffer
/// ([`lie`]): sends, their copies; of the copies, sorted by where they go
/// in their send and each held against the furthest byte those before it
/// reach, those that begin before it, at it (and of these, those whose
/// upload piece also begins where that copy's ends), within [`LIE_NEAR`]
/// bytes behind it and those bytes, within [`LIE_CLOSE`] and those bytes,
/// and further.
static LIE: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
const LIE_NEAR: u64 = 64;
const LIE_CLOSE: u64 = 4096;

/// Counts how the copies of one send, as they were queued, lie in the card
/// buffer ([`LIE`]), for
/// what fewer and larger copies could be: copies that touch are one copy
/// if their upload pieces touch as well; copies with a gap between are one
/// only by a copy that writes the gap too.
fn lie(all: &Gathered<ID3D12Resource>) {
    let buffer = |q: &Queued| &all.pieces[q.piece as usize].buffer;
    let mut order: Vec<&Queued> = all.copies.iter().collect();
    order.sort_unstable_by_key(|q| q.at);
    let mut counts = [0u64; 10];
    (counts[0], counts[1]) = (1, order.len() as u64);
    // The copy before that reaches furthest.
    let mut reach: Option<&Queued> = None;
    for q in order {
        if let Some(r) = reach {
            let end = r.at + r.len;
            match q.at.checked_sub(end) {
                None => counts[2] += 1,
                Some(0) => {
                    counts[3] += 1;
                    counts[4] += u64::from(buffer(q) == buffer(r) && q.offset == r.offset + r.len);
                }
                Some(gap) if gap <= LIE_NEAR => (counts[5], counts[6]) = (counts[5] + 1, counts[6] + gap),
                Some(gap) if gap <= LIE_CLOSE => (counts[7], counts[8]) = (counts[7] + 1, counts[8] + gap),
                Some(_) => counts[9] += 1,
            }
            if q.at + q.len <= end {
                continue;
            }
        }
        reach = Some(q);
    }
    for (sum, n) in LIE.iter().zip(counts) {
        sum.fetch_add(n, Ordering::Relaxed);
    }
}

/// Behind [`line`], where sends were counted ([`lie`]).
fn lie_line(frames: f64) {
    let c = LIE.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    if c[0] == 0.0 {
        return;
    }
    tracing::info!(
        "the fed graphics heap's copies by where they lie (LEONIDA_CARD_TIMES), per frame: {:.1} sends of {:.1} copies; sorted by where they go in their send, each against the furthest byte those before it reach: {:.1} begin          before it, {:.1} at it ({:.1} of them with their upload pieces touching too), {:.1} within {LIE_NEAR} bytes          behind it ({:.0} bytes between), {:.1} within {LIE_CLOSE} ({:.1} KB between), {:.1} further; the first of          each send and those further make {:.1} blocks",
        c[0],
        c[1],
        c[2],
        c[3],
        c[4],
        c[5],
        c[6],
        c[7],
        c[8] / 1e3,
        c[9],
        c[0] + c[9],
    );
}

/// Whether copies wait for a submission ([`send`]).
pub(crate) fn queued() -> bool {
    QUEUED.load(Ordering::Acquire)
}

/// What [`gather`] took.
struct Batch<B> {
    all: Gathered<B>,
    /// The copies as they were queued, before grouping.
    queued: usize,
    /// Whether they are grouped ([`queue::settle`]).
    grouped: bool,
    /// Nanoseconds taken to put them in order (with [`stats_on`]).
    ordering: u64,
    /// The card buffer (none on the tests' lanes).
    to: Option<ID3D12Resource>,
}

/// Every copy queued so far on `lanes`, taken with all of them held at once,
/// in the order of their numbers ([`Feed`]) or, with `group`, grouped
/// ([`queue::settle`]); then, with the locks let go, the wait for the copies'
/// bytes, every lane's ([`readers_done`]). With the readers' ([`Readers`])
/// whatever comes out, so that no piece cut is given back while one is
/// written. `room`: for how many copies, made before the locks; `look`: shown
/// them as they were queued.
fn gather<B: PartialEq>(
    lanes: &[Lane<B>],
    room: usize,
    group: bool,
    look: impl FnOnce(&Gathered<B>),
) -> Option<Batch<B>> {
    let mut all = Gathered::with_room(room);
    let mut held = hold_all(lanes);
    QUEUED.store(false, Ordering::Release);
    let mut readers = Vec::with_capacity(held.len());
    for feed in &mut held {
        readers.extend(feed.readers.take());
        feed.queue.take_into(&mut all);
    }
    let to = held[0].heap.as_ref().map(|heap| heap.shadow.buffer.clone());
    drop(held);
    let queued = all.copies.len();
    if queued > 0 {
        look(&all);
    }
    // While the last readers are at work.
    let since = stats_on().then(std::time::Instant::now);
    let pieces = &all.pieces;
    let same = |a: u32, b: u32| pieces[a as usize].buffer == pieces[b as usize].buffer;
    let grouped = group.then(|| queue::settle(&all.copies, same)).flatten();
    let is_grouped = grouped.is_some();
    match grouped {
        Some(grouped) => all.copies = grouped,
        None => all.in_order(),
    }
    let ordering = since.map_or(0, |s| s.elapsed().as_nanos() as u64);
    readers_done((), readers);
    (queued > 0).then_some(Batch { all, queued, grouped: is_grouped, ordering, to })
}

/// The copies queued for the fed heap ([`gather`]), their staging pieces taken
/// by submission `number`: sent with others' ([`send`] alone), by
/// `Host::submit` in one `copy_send` call with disjoint `small_send` copies.
pub(crate) fn take_for_send(number: u64) -> Option<Drained> {
    // Room for as many as the last drain took.
    static LAST: AtomicUsize = AtomicUsize::new(0);
    let batch = gather(used(), LAST.load(Ordering::Relaxed), crate::perf_flags::feed_group(), |all| {
        if crate::cardzones::times() {
            lie(all);
        }
    });
    LAST.store(batch.as_ref().map_or(0, |b| b.queued), Ordering::Relaxed);
    let Batch { all, queued, grouped, ordering, to } = batch?;
    {
        let mut staging = staging();
        for piece in &all.pieces {
            staging.taken(piece.arena, number);
        }
    }
    sent(&all, queued, grouped, ordering);
    let Gathered { copies, pieces, .. } = all;
    Some(Drained { grouped, copies, pieces, to: to? })
}

/// Ahead of host submission `number`'s lists: every copy queued so far goes
/// to the copy queue (`Host::copy_send_refs`), grouped or else in the order of
/// their numbers ([`gather`]), the staging pieces taken by `number`. The submission's queue goes behind them where
/// its lists are sent (`Host::behind_copies`).
pub(crate) fn send(host: &crate::host::Host, number: u64) {
    let Some(drained) = take_for_send(number) else { return };
    let copies: Vec<CopyRef<'_>> = drained.refs().collect();
    host.copy_send_refs(number, &copies, drained.grouped());
    drop(copies);
    // A buffer of its own is kept until this submission has finished (its
    // queue ran behind the copy); an arena's piece by its arena.
    for (buffer, _) in drained.own_buffers() {
        crate::host::retire(buffer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old_outside(from: usize, to: usize, skip: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut at = from;
        for &(a, b) in skip.iter().filter(|&&(a, b)| a < to && b > from) {
            if a > at {
                out.push((at, a));
            }
            at = at.max(b);
        }
        if at < to {
            out.push((at, to));
        }
        out
    }

    #[test]
    fn outside_stack_first_matches_reference_and_avoids_heap_alloc() {
        // Common no-overlap fast path: 0 heap allocation.
        let skip = [(0x1000, 0x2000), (0x5000, 0x6000)];
        let pieces = outside(0x2000, 0x5000, &skip);
        assert_eq!(pieces.spilled.capacity(), 0);
        assert_eq!(pieces.into_iter().collect::<Vec<_>>(), vec![(0x2000, 0x5000)]);

        // Empty range or fully skipped range.
        assert!(outside(0x1200, 0x1800, &skip).into_iter().collect::<Vec<_>>().is_empty());
        assert!(outside(0x3000, 0x3000, &skip).into_iter().collect::<Vec<_>>().is_empty());

        // Spill past OUTSIDE_INLINE (7 disjoint pieces).
        let many_skip: Vec<(usize, usize)> = (0..6).map(|i| (100 + i * 20, 110 + i * 20)).collect();
        let got: Vec<_> = outside(90, 230, &many_skip).into_iter().collect();
        let expected = old_outside(90, 230, &many_skip);
        assert_eq!(got, expected);
        assert_eq!(got.len(), 7);

        // Randomized equivalence over 500 cases.
        let mut seed = 0xCAFE_BABE_1357_2468u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..500 {
            let mut skip = Vec::new();
            let mut cur = (next() % 40) as usize;
            let n = (next() % 10) as usize;
            for _ in 0..n {
                let len = 1 + (next() % 20) as usize;
                skip.push((cur, cur + len));
                cur += len + 1 + (next() % 20) as usize;
            }
            let from = (next() % 250) as usize;
            let to = from + (next() % 200) as usize;
            let pieces = outside(from, to, &skip);
            let got: Vec<_> = pieces.iter().copied().collect();
            let got_into: Vec<_> = pieces.into_iter().collect();
            let expected = old_outside(from, to, &skip);
            assert_eq!(got, expected, "from={from} to={to} skip={skip:?}");
            assert_eq!(got_into, expected);
        }
    }

    #[test]
    fn queued_mirror_concurrent_append_and_drain_never_hides_nonempty_queue() {
        use std::sync::atomic::AtomicUsize;

        // Mirrors the exact `FEEDS` + `QUEUED` protocol, one lane of it:
        // - Producers hold mutex, either coalesce into `last_mut()` or push and
        //   set `flag.store(true, Release)` only when transitioning empty -> non-empty.
        // - Drainers gate on `flag.load(Acquire)`, take mutex, store `flag.store(false, Release)`,
        //   and drain via `mem::take`.
        struct MockFeed {
            flag: AtomicBool,
            queue: Mutex<Vec<(u64, u64, u32)>>, // (at, len, pieces)
        }

        let feed = Arc::new(MockFeed { flag: AtomicBool::new(false), queue: Mutex::new(Vec::new()) });
        let stop = Arc::new(AtomicBool::new(false));
        let drained_pieces = Arc::new(AtomicUsize::new(0));

        const PRODUCERS: usize = 4;
        const ITEMS_PER_PRODUCER: usize = 4_000;

        let mut consumers = Vec::new();
        for _ in 0..2 {
            let f = Arc::clone(&feed);
            let stop = Arc::clone(&stop);
            let drained = Arc::clone(&drained_pieces);
            consumers.push(std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if f.flag.load(Ordering::Acquire) {
                        let batch = {
                            let mut q = f.queue.lock().unwrap();
                            f.flag.store(false, Ordering::Release);
                            if q.is_empty() {
                                continue;
                            }
                            std::mem::take(&mut *q)
                        };
                        let pieces: usize = batch.iter().map(|&(_, _, p)| p as usize).sum();
                        drained.fetch_add(pieces, Ordering::Relaxed);
                    } else {
                        std::thread::yield_now();
                    }
                }
            }));
        }

        let mut producers = Vec::new();
        for tid in 0..PRODUCERS {
            let f = Arc::clone(&feed);
            producers.push(std::thread::spawn(move || {
                for i in 0..ITEMS_PER_PRODUCER {
                    let mut q = f.queue.lock().unwrap();
                    let at = ((tid * ITEMS_PER_PRODUCER + i) as u64) * 256;
                    // Exercise both the coalescing branch (no flag write) and the empty -> non-empty branch.
                    if let Some(prev) = q.last_mut()
                        && prev.0 + prev.1 == at
                    {
                        prev.1 += 256;
                        prev.2 += 1;
                    } else {
                        let was_empty = q.is_empty();
                        q.push((at, 256, 1));
                        if was_empty {
                            f.flag.store(true, Ordering::Release);
                        }
                    }
                }
            }));
        }

        for p in producers {
            p.join().unwrap();
        }
        stop.store(true, Ordering::Release);
        for c in consumers {
            c.join().unwrap();
        }

        // One final check using ONLY the `QUEUED` mirror: if anything remained in the queue,
        // `flag` MUST be true (never hidden behind `false`).
        if feed.flag.load(Ordering::Acquire) {
            let batch = {
                let mut q = feed.queue.lock().unwrap();
                feed.flag.store(false, Ordering::Release);
                std::mem::take(&mut *q)
            };
            let pieces: usize = batch.iter().map(|&(_, _, p)| p as usize).sum();
            drained_pieces.fetch_add(pieces, Ordering::Relaxed);
        }

        assert!(
            feed.queue.lock().unwrap().is_empty(),
            "non-empty queue was hidden behind QUEUED == false"
        );
        assert!(!feed.flag.load(Ordering::Acquire));
        assert_eq!(drained_pieces.load(Ordering::Relaxed), PRODUCERS * ITEMS_PER_PRODUCER);
    }

    #[test]
    #[ignore = "manual release benchmark"]
    fn benchmark_heapfeed_outside_and_coalesce() {
        use std::hint::black_box;
        use std::time::Instant;

        // 1. outside() on 4 cards_own ranges x 2,000,000 announcements.
        const ANNOUNCE: usize = 2_000_000;
        let skip = [(0x10_0000, 0x20_0000), (0x40_0000, 0x50_0000), (0x80_0000, 0x90_0000), (0xC0_0000, 0xD0_0000)];
        let ranges = [(0x25_0000, 0x25_1000), (0x35_0000, 0x45_0000), (0x01_0000, 0x02_0000), (0xE0_0000, 0xE1_0000)];

        let t0 = Instant::now();
        let mut old_bytes = 0usize;
        for i in 0..ANNOUNCE {
            let (from, to) = ranges[i & 3];
            for (a, b) in old_outside(black_box(from), black_box(to), black_box(&skip)) {
                old_bytes += b - a;
            }
        }
        let old_outside_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let t1 = Instant::now();
        let mut new_bytes = 0usize;
        for i in 0..ANNOUNCE {
            let (from, to) = ranges[i & 3];
            for (a, b) in outside(black_box(from), black_box(to), black_box(&skip)) {
                new_bytes += b - a;
            }
        }
        let new_outside_ms = t1.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(old_bytes, new_bytes);

        println!(
            "heapfeed outside() ({ANNOUNCE} announcements, 4 cards_own ranges): old={old_outside_ms:.2} ms -> new={new_outside_ms:.2} ms ({:.2}x)",
            old_outside_ms / new_outside_ms
        );
    }

    /// What the drain protocol's tests see of it ([`Taking::now`],
    /// [`readers_done`], [`Held`]).
    pub(in crate::heapfeed) mod hook {
        use std::cell::{Cell, RefCell};
        use std::sync::OnceLock;
        use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

        thread_local! {
            /// Feed locks (or the tests' stand-ins) held by this thread.
            pub(in crate::heapfeed) static HELD: Cell<u32> = const { Cell::new(0) };
            /// The generation of the piece this reader is writing.
            static WRITING: Cell<u32> = const { Cell::new(0) };
        }

        /// The test's upload memory: pieces of [`PIECE`] bytes, each with a
        /// generation (one more each time it is cut) and whether it is cut.
        pub(in crate::heapfeed) struct Arena {
            pub base: usize,
            pub generation: Vec<AtomicU32>,
            /// 1: cut (its copy queued or drained, not yet given back).
            pub cut: Vec<AtomicU32>,
        }
        pub(in crate::heapfeed) const PIECE: usize = 64;
        pub(in crate::heapfeed) static ARENA: OnceLock<Arena> = OnceLock::new();
        /// Every this many reads, the reader sleeps a little first; every
        /// other read it yields, so that drains find readers at work.
        pub(in crate::heapfeed) static SLOW_EVERY: AtomicU64 = AtomicU64::new(0);
        static READS: AtomicU64 = AtomicU64::new(0);

        fn piece(data: *mut u8) -> Option<(&'static Arena, usize)> {
            let arena = ARENA.get()?;
            let i = (data as usize).checked_sub(arena.base)? / PIECE;
            (i < arena.cut.len()).then_some((arena, i))
        }

        /// A reader is about to write `data` (after the lock).
        pub(in crate::heapfeed) fn reading(data: *mut u8) {
            let Some((arena, i)) = piece(data) else { return };
            assert_eq!(arena.cut[i].load(Ordering::Acquire), 1, "a reader writes a piece given back");
            WRITING.with(|w| w.set(arena.generation[i].load(Ordering::Acquire)));
            let slow = SLOW_EVERY.load(Ordering::Relaxed);
            let n = READS.fetch_add(1, Ordering::Relaxed);
            if slow != 0 && n % slow == 0 {
                std::thread::sleep(std::time::Duration::from_micros(300));
            } else if n % 2 == 0 {
                std::thread::yield_now();
            }
        }

        /// A reader has written `data`, and its drain may not have gone on.
        pub(in crate::heapfeed) fn taken(data: *mut u8) {
            let Some((arena, i)) = piece(data) else { return };
            assert_eq!(arena.cut[i].load(Ordering::Acquire), 1, "a reader wrote a piece given back");
            assert_eq!(
                WRITING.with(Cell::get),
                arena.generation[i].load(Ordering::Acquire),
                "a reader wrote a piece cut again"
            );
        }

        /// What a test has happen at a moment of the code it runs, on its own
        /// thread.
        type Then = RefCell<Option<Box<dyn FnMut()>>>;

        thread_local! {
            /// Each time an announcement's bytes have been read ([`super::take`]).
            pub(in crate::heapfeed) static AFTER_READ: Then = const { RefCell::new(None) };
            /// Before each lane is taken from ([`super::Queue::take_into`]).
            pub(in crate::heapfeed) static BEFORE_LANE: Then = const { RefCell::new(None) };
        }

        /// Runs what is set, not again for what it does itself.
        fn run(then: &'static std::thread::LocalKey<Then>) {
            if let Some(mut f) = then.take() {
                f();
                then.replace(Some(f));
            }
        }

        /// Dropped once an announcement's bytes have been read.
        pub(in crate::heapfeed) struct Read;

        impl Drop for Read {
            fn drop(&mut self) {
                run(&AFTER_READ);
            }
        }

        pub(in crate::heapfeed) fn before_lane() {
            run(&BEFORE_LANE);
        }

        /// A drain is about to wait for readers.
        pub(in crate::heapfeed) fn waiting() {
            assert_eq!(HELD.with(Cell::get), 0, "a drain waits for its readers with the feed's lock held");
        }
    }

    /// The tests' stand-in for the feed: the readers of the queue and the
    /// queue (piece, the byte its 64 bytes must hold), the pieces not cut.
    struct DrainFeed {
        readers: Option<Arc<Readers>>,
        queued: Vec<(usize, u8)>,
        free: Vec<usize>,
    }

    static MOCK: Mutex<DrainFeed> = Mutex::new(DrainFeed { readers: None, queued: Vec::new(), free: Vec::new() });

    fn mock() -> Held<'static, DrainFeed> {
        Held::new(MOCK.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Several announcing threads, each taking its bytes after the lock
    /// (some sections hold more than [`Taking`] keeps, taken under the lock),
    /// and a drainer: every copy drained holds its announcement's bytes when
    /// the drain goes on, no reader writes a piece given back or cut again,
    /// and the drain never waits with the lock held ([`hook::waiting`]).
    #[test]
    fn drains_wait_for_their_readers_with_the_lock_let_go() {
        use std::sync::atomic::AtomicU32;
        const PIECES: usize = 256;
        const THREADS: usize = 6;
        const SECTIONS: usize = 400;
        // The pieces' memory, reached only through raw pointers: readers
        // write it, the drainer reads and poisons it once they are done.
        let base = Box::leak(vec![0u8; PIECES * hook::PIECE].into_boxed_slice()).as_mut_ptr() as usize;
        let arena = hook::ARENA.get_or_init(|| hook::Arena {
            base,
            generation: (0..PIECES).map(|_| AtomicU32::new(0)).collect(),
            cut: (0..PIECES).map(|_| AtomicU32::new(0)).collect(),
        });
        assert_eq!(arena.base, base, "one test sets the arena");
        hook::SLOW_EVERY.store(7, Ordering::Relaxed);
        mock().free = (0..PIECES).collect();
        let waits_before = DRAIN[WAITS].load(Ordering::Relaxed);

        let announced = Arc::new(AtomicU64::new(0));
        let running = Arc::new(AtomicUsize::new(THREADS));
        let threads: Vec<_> = (0..THREADS)
            .map(|t| {
                let (announced, running) = (Arc::clone(&announced), Arc::clone(&running));
                std::thread::spawn(move || {
                    // This thread's title memory: one block per range of a section.
                    let mut title = vec![0u8; 6 * hook::PIECE];
                    for s in 0..SECTIONS {
                        // 1 to 6 ranges in one section of the lock, as
                        // `written` queues them: past 4, taken under the lock.
                        let ranges = 1 + (s + t) % 6;
                        for r in 0..ranges {
                            let value = (t * 37 + s * 11 + r * 5) as u8 | 1;
                            title[r * hook::PIECE..(r + 1) * hook::PIECE].fill(value);
                        }
                        let mut taking = Taking::new();
                        loop {
                            let mut feed = mock();
                            if feed.free.len() < ranges {
                                drop(feed);
                                std::thread::yield_now();
                                continue;
                            }
                            let feed = &mut *feed;
                            for r in 0..ranges {
                                let i = feed.free.pop().unwrap();
                                arena.generation[i].fetch_add(1, Ordering::AcqRel);
                                arena.cut[i].store(1, Ordering::Release);
                                let data = (base + i * hook::PIECE) as *mut u8;
                                let from = title[r * hook::PIECE..].as_ptr() as usize;
                                if !taking.later(&mut feed.readers, from, data, hook::PIECE) {
                                    take(from, data, hook::PIECE);
                                }
                                feed.queued.push((i, title[r * hook::PIECE]));
                            }
                            break;
                        }
                        // The section let go: the bytes after the lock.
                        taking.now();
                        announced.fetch_add(ranges as u64, Ordering::Relaxed);
                    }
                    running.fetch_sub(1, Ordering::Release);
                })
            })
            .collect();

        let piece = |i: usize| (base + i * hook::PIECE) as *mut u8;
        let mut drained = 0u64;
        loop {
            let done = running.load(Ordering::Acquire) == 0;
            let mut feed = mock();
            let readers = feed.readers.take();
            let queued = std::mem::take(&mut feed.queued);
            readers_done(feed, readers);
            for &(i, value) in &queued {
                // SAFETY: the piece is the arena's, cut, and its reader is
                // done (`readers_done`): no thread writes it.
                let bytes = unsafe { std::slice::from_raw_parts(piece(i), hook::PIECE) };
                assert!(bytes.iter().all(|&b| b == value), "a drained copy without its bytes");
            }
            // Given back: poisoned, then free to be cut again.
            for &(i, _) in &queued {
                arena.cut[i].store(0, Ordering::Release);
                // SAFETY: as above, and not yet free to be cut again.
                unsafe { std::ptr::write_bytes(piece(i), 0xDD, hook::PIECE) };
            }
            drained += queued.len() as u64;
            mock().free.extend(queued.iter().map(|&(i, _)| i));
            if done && mock().queued.is_empty() {
                break;
            }
            std::thread::yield_now();
        }
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(drained, announced.load(Ordering::Relaxed));
        assert!(mock().readers.as_ref().is_none_or(|r| r.at_work.load(Ordering::Relaxed) == 0));
        assert!(DRAIN[WAITS].load(Ordering::Relaxed) > waits_before, "no drain found a reader at work");
    }

    /// The tests' upload memory: an allocation for each piece, its address its
    /// buffer. [`go_up`] gives it back here, for the next piece of its size: a
    /// reader its drain did not wait for then writes another's bytes.
    struct Memory;

    static GIVEN_BACK: Mutex<Vec<Cut<usize>>> = Mutex::new(Vec::new());

    impl Upload<usize> for Memory {
        type Want = std::convert::Infallible;

        fn fresh(&self) -> bool {
            false
        }

        fn cut(&mut self, bytes: u64) -> Result<(Cut<usize>, u64, *mut u8), Self::Want> {
            let mut back = GIVEN_BACK.lock().unwrap_or_else(|e| e.into_inner());
            let data = match back.iter().position(|p| p.bytes == bytes) {
                Some(i) => back.swap_remove(i).buffer as *mut u8,
                None => Box::leak(vec![0xEEu8; bytes as usize].into_boxed_slice()).as_mut_ptr(),
            };
            Ok((Cut { buffer: data as usize, arena: None, bytes }, 0, data))
        }
    }

    /// Lanes as the feed's, on memory of the test's own.
    fn test_lanes(n: usize) -> &'static [Lane<usize>] {
        Box::leak((0..n).map(|_| Lane(Mutex::new(Feed::new()))).collect())
    }

    /// Title memory of `len` bytes, reached through raw pointers only.
    fn test_title(len: usize) -> usize {
        Box::leak(vec![0u8; len].into_boxed_slice()).as_mut_ptr() as usize
    }

    fn title_writes(title: usize, from: usize, len: usize, value: impl Fn(usize) -> u8) {
        for i in from..from + len {
            // SAFETY: in the test's title memory. Where a copy reads it
            // meanwhile, a later one holds it whole.
            unsafe { ((title + i) as *mut u8).write_volatile(value(i)) };
        }
    }

    /// An announcement of `[from, from + len)` on `lane`, as [`written`] makes
    /// it; with `later`, its bytes still to be taken.
    fn announce(lane: &Lane<usize>, title: usize, from: usize, len: usize, later: Option<&mut Taking>) -> usize {
        let span = (title + from, title + from + len);
        let (kept, wanted) = hold(lane).announce(title, span, Event::Layer, &mut Memory, later);
        assert!(wanted.is_none());
        kept
    }

    /// A drain of `lanes` ([`gather`]) and its copies into `card`.
    fn go_up(lanes: &[Lane<usize>], card: &mut [u8], group: bool, look: impl FnOnce(&Gathered<usize>)) {
        let Some(Batch { all, .. }) = gather(lanes, 0, group, look) else { return };
        for q in &all.copies {
            let from = all.pieces[q.piece as usize].buffer + q.offset as usize;
            // SAFETY: in the piece, whose readers are done.
            let bytes = unsafe { std::slice::from_raw_parts(from as *const u8, q.len as usize) };
            card[q.at as usize..(q.at + q.len) as usize].copy_from_slice(bytes);
        }
        for p in &all.pieces {
            // SAFETY: this piece's alone until it is given back.
            unsafe { std::ptr::write_bytes(p.buffer as *mut u8, 0xEE, p.bytes as usize) };
        }
        GIVEN_BACK.lock().unwrap_or_else(|e| e.into_inner()).extend(all.pieces);
    }

    /// Threads write title memory and announce it on lanes of their own, over
    /// one another's bytes and across one another's ranges, some taking the
    /// bytes after the title has let others write them again; drains run
    /// meanwhile too. Each time all have announced, the card holds title
    /// memory byte for byte: an older copy never lands on a newer one, in a
    /// drain or between two.
    #[test]
    fn lanes_leave_the_last_bytes_announced() {
        const THREADS: usize = 6;
        const ROUNDS: usize = 600;
        const WRITES: usize = 8;
        const BLOCK: usize = 64;
        const BLOCKS: usize = 24;
        let lanes = test_lanes(4);
        let title = test_title(BLOCKS * BLOCK);
        // The title's own locks: who writes a block.
        let owned: Arc<Vec<Mutex<()>>> = Arc::new((0..BLOCKS).map(|_| Mutex::new(())).collect());
        // A round's start, and its end, met by every thread and the drainer.
        let round = Arc::new(std::sync::Barrier::new(THREADS + 1));
        let threads: Vec<_> = (0..THREADS)
            .map(|t| {
                let (owned, round) = (Arc::clone(&owned), Arc::clone(&round));
                std::thread::spawn(move || {
                    let mut seed = 0x1234_5678_9ABC_DEF1u64.wrapping_mul(2 * t as u64 + 1);
                    let mut below = |n: usize| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        (seed % n as u64) as usize
                    };
                    for w in 0..ROUNDS * WRITES {
                        if w % WRITES == 0 {
                            round.wait();
                        }
                        let from = below(BLOCKS * BLOCK - 1);
                        let len = 1 + below((BLOCKS * BLOCK - from).min(5 * BLOCK));
                        let blocks: Vec<_> =
                            (from / BLOCK..=(from + len - 1) / BLOCK).map(|b| owned[b].lock().unwrap()).collect();
                        title_writes(title, from, len, |i| (t * 41 + w * 7 + i) as u8);
                        let mut taking = Taking::new();
                        announce(&lanes[t % 4], title, from, len, (w % 4 != 0).then_some(&mut taking));
                        drop(blocks);
                        if w % 5 == 0 {
                            std::thread::yield_now();
                        }
                        taking.now();
                        if w % WRITES == WRITES - 1 {
                            round.wait();
                        }
                    }
                })
            })
            .collect();

        let mut card = vec![0u8; BLOCKS * BLOCK];
        let mut mixed = 0;
        // Three drains a round: two beside the threads, one behind them.
        for drain in 0..3 * ROUNDS {
            match drain % 3 {
                0 => drop(round.wait()),
                2 => drop(round.wait()),
                _ => std::thread::yield_now(),
            }
            go_up(lanes, &mut card, drain % 2 == 0, |all| {
                mixed += usize::from(!all.copies.is_sorted_by_key(|q| q.seq));
            });
            if drain % 3 == 2 {
                // SAFETY: every thread waits for the next round, or is done.
                let title = unsafe { std::slice::from_raw_parts(title as *const u8, BLOCKS * BLOCK) };
                assert!(card == title, "the card holds bytes the title wrote over (round {})", drain / 3);
            }
        }
        for t in threads {
            t.join().unwrap();
        }
        assert!(mixed > 0, "no drain took lanes out of order");
    }

    /// Bytes written and announced again on another lane between the reading
    /// of an announcement's bytes and the end of its section: its copy is
    /// numbered before that reading, so the newer one is the last.
    #[test]
    fn a_copy_is_numbered_before_its_bytes_are_read() {
        let (lanes, title) = (test_lanes(2), test_title(64));
        title_writes(title, 0, 64, |_| 1);
        let mut again = Some(());
        hook::AFTER_READ.replace(Some(Box::new(move || {
            if again.take().is_some() {
                title_writes(title, 0, 64, |_| 2);
                announce(&lanes[1], title, 0, 64, None);
            }
        })));
        announce(&lanes[0], title, 0, 64, None);
        hook::AFTER_READ.replace(None);
        let mut card = vec![0u8; 64];
        go_up(lanes, &mut card, false, |all| assert_eq!(all.copies.len(), 2));
        assert_eq!(card, [2; 64]);
    }

    /// While a drain takes the lanes, an announcement finds none of them let
    /// go: let go one by one, the first would leave this older copy for the
    /// next drain and the last the newer one for this drain.
    #[test]
    fn a_drain_takes_every_lane_at_once() {
        let (lanes, title) = (test_lanes(3), test_title(64));
        for lane in lanes {
            title_writes(title, 0, 64, |_| 1);
            announce(lane, title, 0, 64, None);
        }
        let mut at = 0;
        hook::BEFORE_LANE.replace(Some(Box::new(move || {
            at += 1;
            let free = |i: usize| lanes[i].0.try_lock().is_ok();
            if at == 2 && free(0) && free(2) {
                title_writes(title, 0, 64, |_| 2);
                announce(&lanes[0], title, 0, 64, None);
                title_writes(title, 0, 64, |_| 3);
                announce(&lanes[2], title, 0, 64, None);
            }
        })));
        let mut card = vec![0u8; 64];
        go_up(lanes, &mut card, false, |_| ());
        hook::BEFORE_LANE.replace(None);
        go_up(lanes, &mut card, false, |_| ());
        // SAFETY: nothing writes it now.
        let title = unsafe { std::slice::from_raw_parts(title as *const u8, 64) };
        assert!(card == title, "the card holds {}, title memory {}", card[0], title[0]);
    }

    /// A drain goes on only once the readers of every lane are done, whichever
    /// is late, and sleeps for one that is long.
    #[test]
    fn a_drain_waits_for_the_readers_of_every_lane() {
        const LANES: usize = 3;
        for late in 0..LANES {
            let (lanes, title) = (test_lanes(LANES), test_title(64 * LANES));
            title_writes(title, 0, 64 * LANES, |i| 1 + (i / 64) as u8);
            let mut taking = Taking::new();
            for (i, lane) in lanes.iter().enumerate() {
                let mut done = Taking::new();
                announce(lane, title, 64 * i, 64, Some(if i == late { &mut taking } else { &mut done }));
                done.now();
            }
            let slept = DRAIN[SLEPT].load(Ordering::Relaxed);
            let (tell, told) = std::sync::mpsc::channel();
            let drainer = std::thread::spawn(move || {
                let mut card = vec![0u8; 64 * LANES];
                go_up(lanes, &mut card, true, |_| ());
                tell.send(()).unwrap();
                card
            });
            let early = told.recv_timeout(std::time::Duration::from_millis(60));
            taking.now();
            assert!(early.is_err(), "a drain went on with a reader of lane {late} at work");
            let card = drainer.join().unwrap();
            assert!(card.iter().enumerate().all(|(i, &b)| b == 1 + (i / 64) as u8), "{card:?}");
            assert!(DRAIN[SLEPT].load(Ordering::Relaxed) > slept, "the drain did not sleep");
        }
    }

    /// The card's own ranges are refused on whichever lane they are announced.
    #[test]
    fn every_lane_refuses_the_cards_own_ranges() {
        let (lanes, title) = (test_lanes(4), test_title(256));
        title_writes(title, 0, 256, |_| 7);
        // Not in order, and two that touch.
        tell_own(lanes, &[(title + 200, title + 220), (title + 32, title + 48), (title + 48, title + 64)]);
        for (i, lane) in lanes.iter().enumerate() {
            assert_eq!(announce(lane, title, 0, 256, None), 256 - 32 - 20, "lane {i}");
            let mut card = vec![0u8; 256];
            go_up(lanes, &mut card, true, |_| ());
            let own = |at: usize| (32..64).contains(&at) || (200..220).contains(&at);
            assert!(card.iter().enumerate().all(|(at, &b)| b == if own(at) { 0 } else { 7 }), "lane {i}");
        }
        tell_own(lanes, &[]);
        assert!(lanes.iter().all(|lane| announce(lane, title, 0, 256, None) == 256));
    }

    /// The hook fails a drain that would wait for readers with a feed lock
    /// held.
    #[test]
    #[should_panic(expected = "with the feed's lock held")]
    fn a_drain_holding_the_lock_is_caught() {
        static OTHER: Mutex<()> = Mutex::new(());
        let readers = Arc::new(Readers::default());
        readers.at_work.store(1, Ordering::Relaxed);
        let _held = Held::new(OTHER.lock().unwrap_or_else(|e| e.into_inner()));
        readers_done((), Some(readers));
    }

    /// An announcement that unwinds between queueing its copies and taking
    /// their bytes takes them and gives its count back: its drain does not
    /// wait for good.
    #[test]
    fn an_unwinding_announcement_gives_its_count_back() {
        let mut open = None;
        let source = [7u8; 16];
        let mut into = [0u8; 32];
        let to = into.as_mut_ptr();
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut taking = Taking::new();
            assert!(taking.later(&mut open, source.as_ptr() as usize, to, 16));
            // SAFETY: `into` is 32 bytes.
            assert!(taking.later(&mut open, source.as_ptr() as usize, unsafe { to.add(16) }, 16));
            panic!("the announcement unwinds");
        }));
        assert!(unwound.is_err());
        let readers = open.take().unwrap();
        assert_eq!(readers.at_work.load(Ordering::Acquire), 0);
        assert_eq!(into, [7u8; 32]);
        readers_done((), Some(readers));
    }
}
