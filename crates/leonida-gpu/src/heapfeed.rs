//! The title's graphics heap as one buffer in the card's memory, fed from
//! title memory at the moments the title states a range of it written.
//!
//! Title memory stays what the title reads and writes. The heap's title
//! buffer (the title's resource over its transient pool, frame heaps and
//! pools) gets one buffer in the card's memory, which shaders bind and
//! which is the layer's only copy of it (`crate::shadow`, the fed heap).
//! Its whole range goes up once when it is made ([`fill`]). After that the
//! title-side hooks call [`written`] with each range the title announces:
//! the bytes are taken from title memory at once, on the caller's thread,
//! under the feed's lock, one of two ways.
//!
//! Fed by copies (the default): they go into upload memory and a copy of
//! them into the card buffer is queued. Ahead of every host submission the
//! copies queued so far go to the copy queue (`crate::host`,
//! `Host::copy_send`), and the submission's queue waits for them
//! (`Host::behind_copies`). With `LEONIDA_FED_STAGE_UNLOCKED` the lock
//! covers the reserve of the upload memory and the queueing of the copy
//! alone: the bytes are taken once it is let go, and a send to the copy
//! queue waits for the copies it took that are still being written
//! ([`WritesInFlight`], [`drained`]).
//!
//! Written in place (`LEONIDA_FED_INPLACE`, the card buffer in card memory
//! the CPU maps, `crate::cardwrite`): they go straight into the card
//! buffer, and the store fence runs before the lock is let go ([`Held`]).
//! Nothing is queued, so no submission sends a copy, waits for one or
//! takes the feed's lock. Alone, nothing of the feed then orders an
//! announcement against a submission: a list finds an announced range on
//! the card because the title announces a range before it submits the
//! lists that read it, and the fence has put the stores on the bus before
//! the announcing thread goes on. With `LEONIDA_FED_INPLACE_WAIT` a
//! submission also waits, ahead of its lists, for every write in place
//! that began before it and for its fence ([`before_lists`]). With
//! `LEONIDA_FED_INPLACE_UNLOCKED` the announcing threads write at once,
//! with no lock of the feed's, each in the count of writes in flight and
//! fenced before it leaves it ([`write_unlocked`]); the wait comes with
//! it, and a change of the card's own ranges waits the same way
//! ([`cards_own`]).
//!
//! Either way nothing comes back from the card and nothing is compared:
//! the card's own writes live in the card buffer alone, and the ranges the
//! card alone writes (the title's frame heaps 4 and 5, [`cards_own`]) are
//! never written from title memory.
//!
//! The feed knows nothing of the title's structures: the hooks turn the
//! title's calls into byte ranges.
//!
//! The feed's lock protects what the feed holds; upload memory is made with
//! no lock held, since a submission with copies queued takes the lock, and
//! the range it was made for is worked out again under the lock before it
//! is cut (`Feed`).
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
//! announcement. That comparison takes the feed's lock at each list's
//! submission. Written in place, a release build never does: a run with
//! the check orders announcements against submissions where a run without
//! it does not, and so does not show a list sent while an announcement is
//! half written.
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
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::{CopyClass, CopyRef};
use crate::shadow::Shadow;
use crate::staging::{Made, Piece, Staging, Want};

mod fastcopy;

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

/// The [`Event`]s in short, in their order (`crate::fedsame`).
const EVENT_NAMES: [&str; EVENTS] =
    ["write-backs", "flip", "transient releases", "transient kicks", "transient retired", "material", "records", "instances", "ours"];

/// Whether the title-side hooks are all in ([`hooked`]).
static HOOKED: AtomicBool = AtomicBool::new(false);

/// Whether the heap is not fed: said once, at the first ask for its title
/// buffer that finds it cannot be ([`feeding`], [`refused`]).
static NOT_FED: AtomicBool = AtomicBool::new(false);

/// The most bytes of a fed heap made in card memory the CPU maps
/// (`LEONIDA_FED_INPLACE`): a larger one is fed by copies.
pub(crate) const INPLACE_MOST: u64 = 1 << 30;

/// With `LEONIDA_FED_INPLACE`: whether the card buffer was made in card
/// memory the CPU maps, or why not (`Shadow::fed_copy`).
pub(crate) static INPLACE: crate::cardwrite::Tally = crate::cardwrite::Tally::new();

/// The title-side hooks are all in: announcements will come. Without this
/// the heap is not fed.
pub fn hooked() {
    HOOKED.store(true, Ordering::Relaxed);
}

/// What tells of the frame's heaps in place of the title's job that writes them back
/// ([`write_back_late`]).
static LATE: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Sets what [`write_back_late`] calls: the hooks' side knows where the frame's heaps are.
pub fn set_late_write_back(tell: fn()) {
    let _ = LATE.set(tell);
}

/// `LEONIDA_LATE_WRITE_BACK` (on; `0` turns it off): a present that comes before the title's job has
/// written the frame's heaps back tells of them itself (`crate::queue`). Whether it did.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
pub(crate) fn write_back_late() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let Some(tell) = LATE.get().filter(|_| on()) else {
        return false;
    };
    let does = crate::flicker::turn("LEONIDA_LATE_WRITE_BACK")
        .unwrap_or_else(|| *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_LATE_WRITE_BACK")));
    if does {
        tell();
    }
    does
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

/// A copy queued: `len` bytes from `offset` of upload buffer `buffer` (cut
/// from arena `arena`, `crate::staging::Piece`), to offset `at` of the card
/// buffer.
pub(crate) struct Queued {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) offset: u64,
    pub(crate) arena: Option<usize>,
    pub(crate) at: u64,
    pub(crate) len: u64,
    /// Number of [`Staging`] arena cuts coalesced into this copy, so
    /// [`Staging::taken`] decrements `waiting` once per cut.
    pieces: u32,
}

/// The card buffer and what it is of.
struct Heap {
    /// Title memory `[start, end)`: the heap's title buffer.
    start: usize,
    end: usize,
    /// Its copy, the fed heap (`Shadow::fed`), which holds the card buffer.
    shadow: Arc<Shadow>,
}

/// What the feed holds, under one lock: an announcement takes its bytes and
/// queues its copy under it, so the copies are queued in the order the
/// bytes were taken, whatever threads announce.
///
/// The lock protects what the feed holds; the host's calls that make memory
/// (upload memory, `crate::staging`) are made with no lock held, since a
/// submission with copies queued takes this lock ([`send`]). Where a range needs upload memory
/// not yet made, the announcement lets the lock go, has it made, takes the
/// lock again and goes on from that range ([`written`], [`fill`]).
struct Feed {
    heap: Option<Heap>,
    queued: Vec<Queued>,
    /// Short ranges taken and not yet queued (`LEONIDA_FED_GATHER`, set at
    /// the first fill): they go into the queue ahead of any range queued
    /// after them, and at every send ([`Feed::flush_gathered`]).
    gather: Option<Gather>,
    staging: Staging,
    /// The ranges the card alone writes, `[from, to)`, sorted and apart
    /// ([`cards_own`]).
    cards_own: Vec<(usize, usize)>,
    /// The card buffer's bytes in card memory the CPU maps, set at the
    /// first fill: ranges are written there and no copy is queued
    /// ([`Feed::queue`]). A clone of the fed copy's (`Shadow::inplace`),
    /// taken by [`fill`] alone ([`FirstFill`]): the feed is the mapping's
    /// one writer, under its lock, or with `LEONIDA_FED_INPLACE_UNLOCKED`
    /// the announcing threads are, each in the count of writes in flight,
    /// through one more clone that [`fill`] makes ([`UNLOCKED`]). The fed copy `heap.shadow` holds the
    /// card buffer for the run ([`FED`]), and the clone holds the buffer
    /// itself, so the bytes are mapped for as long as the feed writes.
    inplace: Option<crate::cardwrite::CardBytes>,
    /// Whether this section of the lock wrote in place and has not run its
    /// store fence yet ([`Held`]).
    unfenced: bool,
    /// What this section of the lock wrote in place, as [`WROTE`] counts
    /// it: added there when the section ends ([`Held`]), or taken by the
    /// first fill ([`Feed::first_fill`]). Then, of its writes of
    /// [`TIMED_LEAST`] bytes or more, the bytes and the nanoseconds of the
    /// write alone.
    wrote: [u64; 5],
    /// This section's place in the count of writes in flight
    /// ([`IN_FLIGHT`]), from its first write in place until its store
    /// fence has run ([`Held`]): a submission that begins meanwhile finds
    /// it ([`before_lists`]).
    entered: Option<InFlightGuard>,
    /// [`Mode::wide`]: the sections' writes in place go in by the wide
    /// copy.
    wide: bool,
    /// `LEONIDA_FED_CHANGED`: the title's long write-back goes up by what
    /// changed (`crate::fedchanged`). `None`: not in force.
    changed: Option<crate::fedchanged::Changed>,
    /// The heap's named parts ([`regions`]), for the check's report.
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
    /// With the check: the pages lists in flight read ([`InFlight`]).
    #[cfg(feature = "diagnostics")]
    inflight: InFlight,
    /// With the check: where [`Feed::note_rewrite`] takes an announced
    /// range's title bytes to compare them, kept from one announcement to
    /// the next (it is as long as the longest range compared so far).
    #[cfg(feature = "diagnostics")]
    census: Vec<u8>,
}

impl Feed {
    const fn empty() -> Feed {
        Feed {
            heap: None,
            queued: Vec::new(),
            gather: None,
            staging: Staging::new("upload memory of the fed graphics heap", uploads_made),
            cards_own: Vec::new(),
            inplace: None,
            unfenced: false,
            wrote: [0; 5],
            entered: None,
            wide: false,
            changed: None,
            #[cfg(feature = "diagnostics")]
            regions: Vec::new(),
            #[cfg(feature = "diagnostics")]
            model: None,
            #[cfg(feature = "diagnostics")]
            follow: Follow::new(),
            #[cfg(feature = "diagnostics")]
            inflight: InFlight::new(),
            #[cfg(feature = "diagnostics")]
            census: Vec::new(),
        }
    }
}

static FEED: Mutex<Feed> = Mutex::new(Feed::empty());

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

/// The fed heap's writes in flight, counted in two slots: a write enters
/// the slot the epoch names and leaves it when it is done; whoever must go
/// after the writes that began before it flips the epoch and waits until
/// the slot it left is empty, so it waits for none that began after.
/// Adapted from a GPL-3.0-or-later port (see docs/credits.md).
struct WritesInFlight {
    /// Its low bit is the slot writes enter now. Flipped with `SeqCst`.
    epoch: AtomicUsize,
    shards: [InFlightShard; IN_FLIGHT_SHARDS],
    /// What a waiter blocks on ([`WritesInFlight::wait`]), and how many do.
    wait_mtx: Mutex<()>,
    wait_cv: Condvar,
    waiters: AtomicUsize,
    /// One flip-and-wait at a time ([`WritesInFlight::settle`]), without
    /// ever holding a writer back.
    drain: Mutex<()>,
}

/// 16 cache-line-padded per-thread shards of the count, so that writers on
/// several threads at once each update a line of their own.
const IN_FLIGHT_SHARDS: usize = 16;

#[repr(align(128))]
struct InFlightShard([AtomicUsize; 2]);

static NEXT_IN_FLIGHT_SHARD: AtomicUsize = AtomicUsize::new(0);

/// The shard this thread counts on (process-wide, whichever count).
#[inline]
fn my_inflight_shard() -> usize {
    thread_local! {
        static IDX: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    }
    IDX.with(|c| {
        let i = c.get();
        if i != usize::MAX {
            i
        } else {
            let assigned = NEXT_IN_FLIGHT_SHARD.fetch_add(1, Ordering::Relaxed) & (IN_FLIGHT_SHARDS - 1);
            c.set(assigned);
            assigned
        }
    })
}

#[cfg(test)]
thread_local! {
    /// What a test has happen once on this thread between an entry's first
    /// read of the slot and its place in the count
    /// ([`WritesInFlight::enter`]).
    static BETWEEN_LOOKS: std::cell::Cell<Option<fn(&WritesInFlight)>> = const { std::cell::Cell::new(None) };
}

/// A write in flight: it leaves the count when this is dropped.
struct InFlightGuard {
    flight: &'static WritesInFlight,
    slot: usize,
    shard: usize,
}

impl Drop for InFlightGuard {
    #[inline]
    fn drop(&mut self) {
        // `SeqCst` pairs with `waiters.fetch_add(1, SeqCst)` in `wait` so a
        // waking thread can never miss a sleeping waiter.
        let prev = self.flight.shards[self.shard].0[self.slot].fetch_sub(1, Ordering::SeqCst);
        if prev == 1 && self.flight.waiters.load(Ordering::SeqCst) != 0 {
            let _g = self.flight.wait_mtx.lock().unwrap_or_else(|e| e.into_inner());
            self.flight.wait_cv.notify_all();
        }
    }
}

impl WritesInFlight {
    const fn new() -> WritesInFlight {
        WritesInFlight {
            epoch: AtomicUsize::new(0),
            shards: [const { InFlightShard([const { AtomicUsize::new(0) }; 2]) }; IN_FLIGHT_SHARDS],
            wait_mtx: Mutex::new(()),
            wait_cv: Condvar::new(),
            waiters: AtomicUsize::new(0),
            drain: Mutex::new(()),
        }
    }

    /// The slot writes enter now.
    #[inline]
    fn slot(&self) -> usize {
        self.epoch.load(Ordering::Acquire) & 1
    }

    /// A writer that holds no lock enters: the slot is read, the count
    /// added, and the slot read again; if a flip came between, the writer
    /// leaves and enters anew. So a writer whose entry came back was in
    /// the count of its slot before any flip that left that slot.
    #[inline]
    fn enter(&'static self) -> InFlightGuard {
        loop {
            let slot = self.epoch.load(Ordering::Acquire) & 1;
            #[cfg(test)]
            if let Some(between) = BETWEEN_LOOKS.take() {
                between(self);
            }
            let g = self.enter_at(slot);
            if (self.epoch.load(Ordering::SeqCst) & 1) == slot {
                return g;
            }
            drop(g);
        }
    }

    /// A writer enters at `slot`, with no second look. Only for a caller
    /// that read [`WritesInFlight::slot`] under the feed's lock and is
    /// still under it, where [`WritesInFlight::flip`] is made too: no flip
    /// can come between the read and the add.
    #[inline]
    fn enter_at(&'static self, slot: usize) -> InFlightGuard {
        // `SeqCst` pairs with `epoch.fetch_xor(1, SeqCst)` and `any`'s
        // `SeqCst` load for the lock-free Dekker handoff.
        let shard = my_inflight_shard();
        self.shards[shard].0[slot].fetch_add(1, Ordering::SeqCst);
        InFlightGuard { flight: self, slot, shard }
    }

    /// Whether a write is in `slot`.
    #[inline]
    fn any(&self, slot: usize) -> bool {
        self.shards.iter().any(|s| s.0[slot].load(Ordering::SeqCst) != 0)
    }

    /// Writes enter the other slot from now on; the answer is the slot
    /// they entered until now, to wait out ([`WritesInFlight::wait`]).
    #[inline]
    fn flip(&self) -> usize {
        self.epoch.fetch_xor(1, Ordering::SeqCst) & 1
    }

    /// Waits for every write in `slot` to finish: whether one was found,
    /// and the nanoseconds waited (the clock is read only when one was).
    /// A short spin, then it blocks on a condition variable: a loop that
    /// gave its time slice away could not give it to a writer of lower
    /// priority, and would starve it.
    #[inline]
    fn wait(&self, slot: usize) -> (bool, u64) {
        if !self.any(slot) {
            return (false, 0);
        }
        let began = std::time::Instant::now();
        let waited = || (true, (began.elapsed().as_nanos() as u64).max(1));
        for _ in 0..64 {
            std::hint::spin_loop();
            if !self.any(slot) {
                return waited();
            }
        }
        self.waiters.fetch_add(1, Ordering::SeqCst);
        let mut g = self.wait_mtx.lock().unwrap_or_else(|e| e.into_inner());
        while self.any(slot) {
            g = self.wait_cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        drop(g);
        self.waiters.fetch_sub(1, Ordering::Release);
        waited()
    }

    /// One flip and what it found, for a caller that holds no lock of the
    /// feed's: with `wait`, whether a write was in the slot left and the
    /// nanoseconds waited for it; without, whether a write is in flight in
    /// either slot (one not waited for outlives flips), and 0.
    fn settle(&self, wait: bool) -> (bool, u64) {
        let _drain = self.drain.lock().unwrap_or_else(|e| e.into_inner());
        let old = self.flip();
        if wait {
            return self.wait(old);
        }
        (self.any(old) || self.any(old ^ 1), 0)
    }
}

/// The feed's lock, held. When it is let go after a range was written in
/// place, the store fence runs first (`crate::cardwrite::fence`): the
/// stores are in write-combining buffers until then, and the fence puts
/// them on the bus before any later store of this thread, so before the
/// next holder of the lock writes and before the announcing thread goes
/// on. That is all it orders. Written in place no submission takes this
/// lock (nothing is queued, [`queued`] stays false): a list is sent after
/// an announcement because the title announces a range before it submits
/// the lists that read it, and the check's census counts where bytes
/// change under a list already sent ([`InFlight`]). `drop` runs before
/// the guard inside is dropped, so the fence is under the lock; what the
/// section wrote in place is counted then ([`WROTE`]). A section that
/// writes in place is in the count of writes in flight from its first
/// write until that fence has run ([`Feed::entered`]): each host
/// submission counts whether it found one ([`before_lists`]), and waits
/// for it with `LEONIDA_FED_INPLACE_WAIT`, for none without.
struct Held(std::sync::MutexGuard<'static, Feed>);

impl std::ops::Deref for Held {
    type Target = Feed;
    fn deref(&self) -> &Feed {
        &self.0
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Feed {
        &mut self.0
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if std::mem::take(&mut self.0.unfenced) {
            crate::cardwrite::fence();
            // Out of the count of writes in flight, after the fence: a
            // submission that waited for this section finds its stores on
            // the bus.
            drop(self.0.entered.take());
            for (count, wrote) in WROTE.iter().zip(std::mem::take(&mut self.0.wrote)) {
                if wrote > 0 {
                    count.fetch_add(wrote, Ordering::Relaxed);
                }
            }
        }
    }
}

fn feed() -> Held {
    Held(FEED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Since the last frame line: the lock sections of announcements that
/// found the feed's lock held and waited for it, and the nanoseconds they
/// waited; then those among them that were writes of the layer's own
/// ([`Event::Layer`], made on the submitting thread), and theirs. Apart
/// from [`COUNTS`], whose lines every announcement writes.
static WAITED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The locks a [`feed_waited`] found held, as it goes to block on one: a
/// test sees its caller blocked by it.
#[cfg(test)]
static BLOCKED_ON: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// `lock` taken, and the time waited for it if it was held: tried first,
/// and when it is free no clock is read.
fn feed_waited(lock: &'static Mutex<Feed>) -> (Held, Option<std::time::Duration>) {
    match lock.try_lock() {
        Ok(feed) => return (Held(feed), None),
        Err(std::sync::TryLockError::Poisoned(e)) => return (Held(e.into_inner()), None),
        Err(std::sync::TryLockError::WouldBlock) => {}
    }
    #[cfg(test)]
    BLOCKED_ON.lock().unwrap_or_else(|e| e.into_inner()).push(lock as *const Mutex<Feed> as usize);
    let began = std::time::Instant::now();
    let feed = Held(lock.lock().unwrap_or_else(|e| e.into_inner()));
    (feed, Some(began.elapsed()))
}

/// An announcement of `event` waited `waited` for the feed's lock
/// ([`WAITED`]).
fn lock_waited(event: Event, waited: std::time::Duration) {
    let ns = waited.as_nanos() as u64;
    WAITED[0].fetch_add(1, Ordering::Relaxed);
    WAITED[1].fetch_add(ns, Ordering::Relaxed);
    if event == Event::Layer {
        WAITED[2].fetch_add(1, Ordering::Relaxed);
        WAITED[3].fetch_add(ns, Ordering::Relaxed);
    }
}

/// Whether the heap is written in place (its card buffer is in card memory
/// the CPU maps), set by [`fill`] before the heap's range is published:
/// asked at every host submission ([`before_lists`]).
static IN_PLACE: AtomicBool = AtomicBool::new(false);

/// Whether a host submission waits for the in-place writes that began
/// before it ([`before_lists`], [`Mode::wait`]), set by [`fill`] before the
/// heap's range is published.
static WAIT: AtomicBool = AtomicBool::new(false);

/// Ahead of a host submission's lists, once its sends to the copy queue
/// are made: written in place, the fed heap queues nothing, so no send
/// meets its writes; the count of writes in flight is flipped here
/// instead, and what was found goes to [`MET`], as a send's does. With
/// `LEONIDA_FED_INPLACE_WAIT` the submission then waits, blocking, until
/// every write in place that began before the flip has ended and fenced:
/// its lists are prepared and sent after those bytes are on the card. The
/// wait is under the submission lock, as a send's wait for the feed's lock
/// is where the heap is fed by copies; nothing a writer does between its
/// entry and its leaving takes that lock. Nothing where the heap is fed by
/// copies or not made (one load).
pub(crate) fn before_lists() {
    lists_met(&IN_FLIGHT, IN_PLACE.load(Ordering::Relaxed), WAIT.load(Ordering::Relaxed));
}

/// [`before_lists`] of `flight`, the heap written `in_place` or not, with
/// the `wait` or without.
fn lists_met(flight: &WritesInFlight, in_place: bool, wait: bool) {
    if !in_place {
        return;
    }
    let (found, ns) = flight.settle(wait);
    MET[0].fetch_add(1, Ordering::Relaxed);
    if found {
        MET[1].fetch_add(1, Ordering::Relaxed);
        MET[2].fetch_add(ns, Ordering::Relaxed);
    }
}

/// The card buffer's mapping for announcements that write with no lock of
/// the feed's ([`Mode::unlocked`]); set: that is how the heap is written.
/// A clone of the feed's own ([`Feed::inplace`]), made by [`fill`] alone,
/// once, before the heap's range is published.
static UNLOCKED: OnceLock<crate::cardwrite::CardBytes> = OnceLock::new();

/// The ranges the card alone writes, for writers that hold no lock: bumped
/// whenever they change ([`cards_published`]), so that each writer's
/// thread refreshes its own snapshot once a change and not at each write.
static CARDS_GEN: AtomicU64 = AtomicU64::new(0);
static CARDS_SNAP: Mutex<Option<Arc<[(usize, usize)]>>> = Mutex::new(None);

thread_local! {
    static CARDS_HERE: std::cell::RefCell<(u64, Arc<[(usize, usize)]>)> =
        std::cell::RefCell::new((0, Arc::from([] as [(usize, usize); 0])));
}

/// The card's own ranges are `own` from now on, for the writers that hold
/// no lock. Called under the feed's lock, which orders two changes.
fn cards_published(own: &[(usize, usize)]) {
    *CARDS_SNAP.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::from(own));
    // (`SeqCst`, as the load: a writer that enters the count after the
    // flip that follows a change reads the generation after this.)
    CARDS_GEN.fetch_add(1, Ordering::SeqCst);
}

/// Calls `f` with this thread's snapshot of the card's own ranges, taken
/// anew if they changed since ([`cards_published`]), without the feed's
/// lock and without touching the shared count of the snapshot's holders.
/// Adapted from a GPL-3.0-or-later port (see docs/credits.md).
#[inline]
fn with_cards_own_here<R>(f: impl FnOnce(&[(usize, usize)]) -> R) -> R {
    let generation = CARDS_GEN.load(Ordering::SeqCst);
    CARDS_HERE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.0 != generation {
            let snap = CARDS_SNAP
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .unwrap_or_else(|| Arc::from([] as [(usize, usize); 0]));
            *slot = (generation, snap);
        }
        f(&slot.1)
    })
}

#[cfg(test)]
thread_local! {
    /// What a test has an unlocked writer do between its last write and
    /// its fence ([`write_unlocked`]), on the writer's thread.
    static BEFORE_FENCE: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

/// Title bytes `[from, to)` of the heap that starts at `start`, but the
/// card's own ranges `own`, straight into the card buffer's mapping with
/// no lock of the feed's held, by a writer that is in the count of writes
/// in flight (`guard`: entered before `own` was read, so that a change of
/// the card's own ranges that this writer did not see waits for it,
/// [`cards_own`]). The store fence runs before the writer leaves the
/// count: a submission that waited for it finds the stores on the bus.
/// The counts are added once, after: into the counts every writer shares,
/// or with `light` (`LEONIDA_FED_LIGHT_COUNTERS`) into this thread's stripe
/// ([`Light`]).
///
/// Two announcements of the same bytes made at the same moment by two
/// threads leave either's read on the card (`noted`: counted with
/// `LEONIDA_CARD_TIMES`, [`note`]). Adapted from a GPL-3.0-or-later port
/// (see docs/credits.md), which runs no fence here.
#[allow(clippy::too_many_arguments)]
fn write_unlocked(
    card: &crate::cardwrite::CardBytes,
    guard: InFlightGuard,
    noted: Option<Notes>,
    light: Option<&'static Light>,
    wide: bool,
    own: &[(usize, usize)],
    start: usize,
    from: usize,
    to: usize,
    event: Event,
) {
    use crate::cardwrite::Wrote;
    let noted = noted.map(|notes| (notes, notes.begin(from, to)));
    let (mut pieces, mut kept, mut faulted) = (0u64, 0usize, 0u64);
    let mut wrote = [0u64; 5];
    for (a, b) in outside(from, to, own) {
        let len = b - a;
        let began = (len >= TIMED_LEAST).then(std::time::Instant::now);
        let how = if wide { card.write_known_wide(a - start, a, len) } else { card.write_known(a - start, a, len) };
        let took = began.map(|began| began.elapsed().as_nanos() as u64);
        pieces += 1;
        kept += len;
        match how {
            Wrote::Outside => wrote[2] += 1,
            how => {
                faulted += u64::from(how != Wrote::Whole);
                wrote[0] += 1;
                wrote[1] += len as u64;
                if let Some(took) = took {
                    wrote[3] += len as u64;
                    wrote[4] += took.max(1);
                }
            }
        }
    }
    if pieces > 0 {
        #[cfg(test)]
        if let Some(stop) = BEFORE_FENCE.get() {
            stop();
        }
        // Kept: the stores are on the bus before this writer leaves the
        // count, whatever the leaving itself does to the buffers.
        crate::cardwrite::fence();
    }
    if let Some((notes, shard)) = noted {
        notes.end(shard);
    }
    drop(guard);
    if let Some(light) = light {
        // The same counts at the same places, on this thread's stripe.
        let here = Some(light.here());
        for (at, wrote) in wrote.into_iter().enumerate() {
            if wrote > 0 {
                tally_into(here, WROTE_AT + at, wrote);
            }
        }
        if pieces > 0 {
            tally_into(here, 2 * event as usize, pieces);
            tally_into(here, 2 * event as usize + 1, kept as u64);
        }
        if faulted > 0 {
            tally_into(here, FAULTED, faulted);
        }
        if kept < to - from {
            tally_into(here, REFUSED, 1);
            tally_into(here, REFUSED + 1, (to - from - kept) as u64);
        }
        return;
    }
    for (count, wrote) in WROTE.iter().zip(wrote) {
        if wrote > 0 {
            count.fetch_add(wrote, Ordering::Relaxed);
        }
    }
    if pieces > 0 {
        count(2 * event as usize, pieces);
        count(2 * event as usize + 1, kept as u64);
    }
    if faulted > 0 {
        count(FAULTED, faulted);
    }
    if kept < to - from {
        count(REFUSED, 1);
        count(REFUSED + 1, (to - from - kept) as u64);
    }
}

/// [`Mode::helpers`], set by [`fill`] before the heap's range is
/// published.
static HELPERS: AtomicBool = AtomicBool::new(false);

/// [`Mode::wide`], set by [`fill`] before the heap's range is published,
/// for the writers that hold no lock (the lock's sections read
/// [`Feed::wide`]).
static WIDE: AtomicBool = AtomicBool::new(false);

/// Whether the processor has AVX2 (asked once, at the first fill).
fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// A batch's copier: the feed's own write of a piece, by the wide copy
/// where that is in force, each piece `noted` while it is written where
/// overlaps are counted.
fn copier_of(wide: bool, noted: bool) -> fastcopy::Copier {
    match (wide, noted) {
        (false, false) => in_place_copy,
        (true, false) => in_place_copy_wide,
        (false, true) => in_place_copy_noted,
        (true, true) => in_place_copy_wide_noted,
    }
}

/// [`in_place_copy`] of a piece noted while it is written, on the line of
/// the thread that writes it (the enqueueing thread or a helper), so that
/// the overlaps counted with `LEONIDA_CARD_TIMES` hold a batch's pieces
/// as they hold a single unlocked write ([`Notes`]).
fn in_place_copy_noted(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> crate::cardwrite::Wrote {
    let shard = NOTES.begin(src, src + len);
    let how = card.write_known(at, src, len);
    NOTES.end(shard);
    how
}

/// [`in_place_copy_noted`] by the wide copy.
fn in_place_copy_wide_noted(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> crate::cardwrite::Wrote {
    let shard = NOTES.begin(src, src + len);
    let how = card.write_known_wide(at, src, len);
    NOTES.end(shard);
    how
}

/// [`in_place_copy`] by the wide copy.
fn in_place_copy_wide(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> crate::cardwrite::Wrote {
    card.write_known_wide(at, src, len)
}

/// A flip's bytes under this are written where they are told of: waking a
/// thread costs as much.
const BESIDE_LEAST: usize = 128 << 10;

/// The frame heaps' ranges `(address, bytes)` the title's write-back did not
/// have, final at the flip: [`written`] of each. With `LEONIDA_FED_FLIP_BESIDE`
/// and the heap written with no lock, a thread of the layer's writes them and
/// the flip goes on: the title's update thread makes it with the render thread
/// idle, which is told to go on right after.
///
/// Each range is in the count of writes in flight before this returns, so the
/// next submission waits for it as for any other ([`before_lists`]), and a
/// change of the card's own ranges too. Its bytes are read a little later than
/// they were: they are final, and the title comes back to that buffer some
/// flips on, behind submissions that waited.
pub fn written_at_flip(ranges: &[(usize, usize)]) {
    let stop = RANGE[1].load(Ordering::Acquire) as usize;
    let bytes: usize = ranges.iter().map(|r| r.1).sum();
    if stop != 0
        && bytes >= BESIDE_LEAST
        && on()
        && crate::perf_flags::fed_flip_beside()
        && let Some(card) = UNLOCKED.get()
        && let Some(writer) = flip_writer()
    {
        let start = RANGE[0].load(Ordering::Acquire) as usize;
        let ranges = ranges.iter().map(|&(a, len)| (a.max(start), a.saturating_add(len).min(stop))).filter(|r| r.0 < r.1);
        leave_to(writer, &IN_FLIGHT, ranges, move |guard, from, to| {
            let noted = crate::cardzones::times().then_some(NOTES);
            let light = LIGHT.load(Ordering::Relaxed).then_some(&LIGHT_COUNTS);
            let wide = WIDE.load(Ordering::Relaxed);
            with_cards_own_here(|own| write_unlocked(card, guard, noted, light, wide, own, start, from, to, Event::Flip));
        });
        return;
    }
    for &(address, len) in ranges {
        written(address, len, Event::Flip);
    }
}

type Work = Box<dyn FnOnce() + Send>;

/// `ranges` left to `writer`'s thread, each entered in `flight` here first:
/// `land` writes one and lets its place in the count go. A writer that is gone
/// is stood in for by this thread.
fn leave_to(
    writer: &std::sync::mpsc::Sender<Work>,
    flight: &'static WritesInFlight,
    ranges: impl Iterator<Item = (usize, usize)>,
    land: impl Fn(InFlightGuard, usize, usize) + Send + 'static,
) {
    let entered: Vec<(InFlightGuard, usize, usize)> = ranges.map(|(from, to)| (flight.enter(), from, to)).collect();
    let work: Work = Box::new(move || entered.into_iter().for_each(|(guard, from, to)| land(guard, from, to)));
    if let Err(std::sync::mpsc::SendError(work)) = writer.send(work) {
        work();
    }
}

/// The thread that writes them, made at the first flip that has some; `None`:
/// there could be none.
fn flip_writer() -> Option<&'static std::sync::mpsc::Sender<Work>> {
    static WRITER: OnceLock<Option<std::sync::mpsc::Sender<Work>>> = OnceLock::new();
    WRITER
        .get_or_init(|| {
            let (writer, work) = std::sync::mpsc::channel::<Work>();
            let serve = crate::ending::waited_for(move || {
                crate::host::frame_thread();
                work.into_iter().for_each(|work| work());
            });
            std::thread::Builder::new().name("leonida-flip".into()).spawn(serve).ok().map(|_| writer)
        })
        .as_ref()
}

/// Whether an enqueue's announcements are to be handed over as one batch
/// ([`written_all`]): false until the heap is made that way, and the hooks
/// then announce one by one, as without the switch.
pub fn helpers_on() -> bool {
    HELPERS.load(Ordering::Relaxed)
}

/// Since the last frame line: batches of an enqueue shared with the
/// helper threads and their bytes; batches written by their own thread
/// alone (too small, one piece, a shared page, the pool busy) and theirs.
static BATCHES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn batched(shared: bool, bytes: usize) {
    batched_into(&BATCHES, shared, bytes);
}

/// A batch of `bytes` counted in `batches` ([`BATCHES`]): shared, or
/// written by its own thread alone.
fn batched_into(batches: &[AtomicU64; 4], shared: bool, bytes: usize) {
    let at = if shared { 0 } else { 2 };
    batches[at].fetch_add(1, Ordering::Relaxed);
    batches[at + 1].fetch_add(bytes as u64, Ordering::Relaxed);
}

/// [`written`] of each range in turn. With `LEONIDA_FED_INPLACE_HELPERS`
/// in force, a batch of at least [`fastcopy::MIN_BYTES`] bytes is written
/// by this thread and the helper threads together, every byte landed and
/// fenced before it returns. The hooks call it for the ranges of one
/// enqueue, on the thread that enqueues. Adapted from a GPL-3.0-or-later
/// port (see docs/credits.md).
pub fn written_all(ranges: &[(usize, usize, Event)]) {
    let direct = routed(ranges, |r| helpers_on() && on() && written_direct_all(r), written);
    if !direct {
        batched(false, batch_bytes(ranges));
    }
}

/// `ranges` offered whole to `shared`; if it does not take them, each to
/// `each`, in order. Whether `shared` took them.
fn routed(ranges: &[(usize, usize, Event)], shared: impl FnOnce(&[(usize, usize, Event)]) -> bool, mut each: impl FnMut(usize, usize, Event)) -> bool {
    if shared(ranges) {
        return true;
    }
    for &(address, len, event) in ranges {
        each(address, len, event);
    }
    false
}

fn batch_bytes(ranges: &[(usize, usize, Event)]) -> usize {
    ranges.iter().fold(0usize, |sum, r| sum.saturating_add(r.1))
}

/// Whether a batch of `bytes` is written as one: the heap made (`stop`),
/// written with no lock (`mapped`), unchecked, and at least `min` bytes.
fn shares(stop: usize, mapped: bool, checking: bool, bytes: usize, min: usize) -> bool {
    stop != 0 && mapped && !checking && bytes >= min
}

/// The batch written with no lock, if it is to be ([`shares`]); false:
/// nothing was done, and the caller announces each range.
fn written_direct_all(ranges: &[(usize, usize, Event)]) -> bool {
    let (start, stop) = (RANGE[0].load(Ordering::Acquire) as usize, RANGE[1].load(Ordering::Acquire) as usize);
    let Some(card) = UNLOCKED.get() else { return false };
    if !shares(stop, true, false, batch_bytes(ranges), fastcopy::MIN_BYTES) {
        return false;
    }
    // One write in flight for the whole batch, entered before the card's
    // own ranges are read ([`write_unlocked`]); the helpers do not enter:
    // they are done before this thread leaves.
    let guard = IN_FLIGHT.enter();
    let here = LIGHT.load(Ordering::Relaxed).then(|| LIGHT_COUNTS.here());
    let tally = |at: usize, n: u64| tally_into(here, at, n);
    let (shared, bytes) =
        with_cards_own_here(|own| batch_into(card, guard, fastcopy::shared(), fastcopy::MIN_BYTES, own, (start, stop), ranges, copier_of(WIDE.load(Ordering::Relaxed), crate::cardzones::times()), tally));
    batched(shared == Some(true), bytes);
    true
}

/// [`written_direct_all`] with everything it takes from the process: the
/// answer is whether the batch was shared and a helper wrote some of it
/// (`None`: written by this thread, piece by piece), and its bytes.
#[allow(clippy::too_many_arguments)]
fn batch_into(
    card: &'static crate::cardwrite::CardBytes,
    guard: InFlightGuard,
    pool: &'static fastcopy::Pool,
    min: usize,
    own: &[(usize, usize)],
    heap: (usize, usize),
    ranges: &[(usize, usize, Event)],
    copy: fastcopy::Copier,
    tally: impl FnMut(usize, u64),
) -> (Option<bool>, usize) {
    let mut plan = Plan::default();
    direct_plan(ranges, heap, own, &mut plan);
    let shared = land(&plan, card, min, pool, copy, tally);
    // Each writer of a shared batch fenced its own stores; this thread's,
    // where it wrote the pieces itself, here. Then out of the count: a
    // submission that waited finds every byte of the batch on the bus.
    if !plan.pieces.is_empty() {
        crate::cardwrite::fence();
    }
    drop(guard);
    (shared, plan.pieces.iter().map(|p| p.len).sum())
}

/// The feed's own write of a piece: in place, the kernel's read if a page
/// faulted, zeros if that cannot read it either.
fn in_place_copy(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> crate::cardwrite::Wrote {
    card.write_known(at, src, len)
}

/// Where a tally's place counts into [`WROTE`], past [`COUNTS`]' places.
const WROTE_AT: usize = 2 * EVENTS + 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Piece `i` of the plan is written.
    Copy(usize),
    /// `n` is added at a place of [`COUNTS`].
    Count(usize, u64),
}

/// What a batch does, fixed before any of it is written: its pieces, and
/// the writes and counts in the order the ranges came.
#[derive(Default)]
struct Plan {
    pieces: Vec<fastcopy::Piece>,
    steps: Vec<Step>,
}

/// Whether `pieces` may be written by several threads at once: two or
/// more, of `min` bytes in all, no two writing one byte of the card buffer
/// and no two reading one page of title memory.
fn shareable(pieces: &[fastcopy::Piece], min: usize) -> bool {
    pieces.len() >= 2 && pieces.iter().map(|p| p.len).sum::<usize>() >= min && !fastcopy::overlapping(pieces) && !fastcopy::sharing_a_page(pieces)
}

/// The plan carried out: shared with `pool` if it may be, else piece by
/// piece on this thread; then its counts, in the plan's order whoever
/// wrote. `Some`: it was shared, and whether a helper wrote some of it.
fn land(
    plan: &Plan,
    card: &'static crate::cardwrite::CardBytes,
    min: usize,
    pool: &'static fastcopy::Pool,
    copy: fastcopy::Copier,
    mut tally: impl FnMut(usize, u64),
) -> Option<bool> {
    use crate::cardwrite::Wrote;
    let landed = if shareable(&plan.pieces, min) { pool.run(card, &plan.pieces, copy) } else { None };
    for &step in &plan.steps {
        match step {
            Step::Copy(i) => {
                let p = plan.pieces[i];
                let how = match &landed {
                    Some(landed) => landed.wrote[i],
                    None => copy(card, p.at, p.src, p.len),
                };
                match how {
                    Wrote::Outside => tally(WROTE_AT + 2, 1),
                    how => {
                        if how != Wrote::Whole {
                            tally(FAULTED, 1);
                        }
                        tally(WROTE_AT, 1);
                        tally(WROTE_AT + 1, p.len as u64);
                    }
                }
            }
            Step::Count(at, n) => tally(at, n),
        }
    }
    landed.map(|l| l.helped)
}

/// The plan of `ranges` over the heap `[start, stop)` but the card's own
/// ranges `own`. Whether any range met the heap.
fn direct_plan(ranges: &[(usize, usize, Event)], heap: (usize, usize), own: &[(usize, usize)], plan: &mut Plan) -> bool {
    let (start, stop) = heap;
    let mut met = false;
    for &(address, len, event) in ranges {
        let end = address.saturating_add(len);
        let (from, to) = (address.max(start), end.min(stop));
        if len == 0 || from >= to {
            continue;
        }
        met = true;
        let mut kept = 0usize;
        for (a, b) in outside(from, to, own) {
            plan.steps.push(Step::Copy(plan.pieces.len()));
            plan.pieces.push(fastcopy::Piece { src: a, at: a - start, len: b - a });
            kept += b - a;
            plan.steps.push(Step::Count(2 * event as usize, 1));
            plan.steps.push(Step::Count(2 * event as usize + 1, (b - a) as u64));
        }
        if kept < to - from {
            plan.steps.push(Step::Count(REFUSED, 1));
            plan.steps.push(Step::Count(REFUSED + 1, (to - from - kept) as u64));
        }
    }
    met
}

/// The process's count of the fed heap's writes in flight
/// ([`WritesInFlight`]): the heap is fed one way for the run, so one count
/// serves whichever path writes outside the feed's lock.
static IN_FLIGHT: WritesInFlight = WritesInFlight::new();

/// Since the last frame line: sends to the copy queue ([`drained`]) and,
/// written in place, host submissions ([`before_lists`]) that flipped the
/// count of writes in flight, those that found a write in flight, and the
/// nanoseconds they waited for it.
static MET: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// What was asked of the feed's writes: the switches, read once, at the
/// first fill.
#[derive(Clone, Copy, Debug, Default)]
struct Asked {
    /// `LEONIDA_FED_STAGE_UNLOCKED`.
    stage_unlocked: bool,
    /// `LEONIDA_FED_INPLACE_WAIT`.
    wait: bool,
    /// `LEONIDA_FED_INPLACE_UNLOCKED`.
    unlocked: bool,
    /// `LEONIDA_FED_INPLACE_HELPERS`.
    helpers: bool,
    /// `LEONIDA_FED_INPLACE_AVX2`.
    avx2: bool,
    /// Not asked, found: whether the processor has AVX2.
    has_avx2: bool,
    /// `LEONIDA_FED_LIGHT_COUNTERS`.
    light: bool,
}

/// What the feed does, fixed at the first fill ([`mode_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mode {
    /// Fed by copies: an announcement reserves its upload memory and
    /// queues its copy under the feed's lock, and writes the upload memory
    /// after it; each send to the copy queue waits for the writes that
    /// were reserved before it ([`STAGE_UNLOCKED`]).
    stage_unlocked: bool,
    /// Written in place: each host submission waits, ahead of its lists,
    /// for the writes in place that began before it ([`WAIT`]).
    wait: bool,
    /// Written in place: an announcement writes with no lock of the
    /// feed's, in the count of writes in flight ([`UNLOCKED`],
    /// [`write_unlocked`]). It needs the wait, and has it.
    unlocked: bool,
    /// Written in place: an enqueue's announcements are written as one
    /// batch, shared with helper threads where it is large enough
    /// ([`HELPERS`], [`written_all`]). It writes with no lock, so it needs
    /// the unlocked writes and the wait, and has them.
    helpers: bool,
    /// Written in place: the bytes go in by the wide copy
    /// (`crate::safecopy::copy_known_wide`), under the lock, with no lock
    /// and in a batch alike ([`WIDE`]).
    wide: bool,
    /// Written in place with no lock: the writers count what they wrote in
    /// stripes of their threads' own ([`LIGHT`], [`Light`]). Only with
    /// the unlocked writes.
    light: bool,
}

/// What the feed does, from how the heap is fed (`in_place`: its card
/// buffer is in card memory the CPU maps), whether the check keeps a model
/// (`checking`: the model and the census have one writer, under the lock)
/// and what was asked.
fn mode_of(in_place: bool, checking: bool, asked: Asked) -> Mode {
    let helpers = in_place && asked.helpers && !checking;
    let unlocked = in_place && (asked.unlocked || asked.helpers) && !checking;
    Mode { stage_unlocked: !in_place && asked.stage_unlocked && !checking, wait: in_place && (asked.wait || unlocked), unlocked, helpers, wide: in_place && asked.avx2 && asked.has_avx2, light: unlocked && asked.light }
}

/// [`Mode::stage_unlocked`], set by [`fill`] before the heap's range is
/// published: an announcement reads it after the range.
static STAGE_UNLOCKED: AtomicBool = AtomicBool::new(false);

/// The switches of the feed's writes that are in force (what [`mode_of`]
/// decided at the first fill, not what was asked), for the minute line.
pub(crate) fn in_force() -> Vec<&'static str> {
    let mut switches = in_force_of(
        STAGE_UNLOCKED.load(Ordering::Relaxed),
        WAIT.load(Ordering::Relaxed),
        UNLOCKED.get().is_some(),
        helpers_on(),
        WIDE.load(Ordering::Relaxed),
    );
    if GATHERING.load(Ordering::Relaxed) {
        switches.push("LEONIDA_FED_GATHER");
    }
    if LIGHT.load(Ordering::Relaxed) {
        switches.push("LEONIDA_FED_LIGHT_COUNTERS");
    }
    switches
}

/// [`in_force`] of what was decided.
fn in_force_of(stage_unlocked: bool, wait: bool, unlocked: bool, helpers: bool, wide: bool) -> Vec<&'static str> {
    let mut switches = Vec::new();
    if stage_unlocked {
        switches.push("LEONIDA_FED_STAGE_UNLOCKED");
    }
    if wait {
        switches.push("LEONIDA_FED_INPLACE_WAIT");
    }
    if unlocked {
        switches.push("LEONIDA_FED_INPLACE_UNLOCKED");
    }
    if helpers {
        switches.push("LEONIDA_FED_INPLACE_HELPERS");
    }
    if wide {
        switches.push("LEONIDA_FED_INPLACE_AVX2");
    }
    switches
}

/// The least bytes of a write that is timed ([`STAGED`]): two clock reads
/// would weigh on a smaller one.
const TIMED_LEAST: usize = 4096;

/// Since the last frame line: the bytes written into upload memory outside
/// the feed's lock by writes of [`TIMED_LEAST`] bytes or more, and the
/// nanoseconds those writes took.
static STAGED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Since the last frame line, with `LEONIDA_CARD_TIMES`: writes made
/// outside the feed's lock whose range met that of another in flight, and
/// the bytes they shared ([`note`]).
static OVERLAP: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The range a writer outside the feed's lock is writing, `[from, to)` of
/// title memory, on a line of its thread's own (as its count,
/// [`my_inflight_shard`]); 0, 0: none.
#[repr(align(128))]
struct Noted([AtomicUsize; 2]);

static NOTED: [Noted; IN_FLIGHT_SHARDS] = [const { Noted([const { AtomicUsize::new(0) }; 2]) }; IN_FLIGHT_SHARDS];

/// The writer on line `shard` begins `[from, to)`: it is noted there, and
/// the answer is the bytes it shares with the ranges the other lines hold,
/// `None` if it meets none. Two announcements of the same bytes made at
/// the same moment are read in either order outside the lock; this counts
/// how often that can be. A floor: more than [`IN_FLIGHT_SHARDS`] threads
/// share lines, and a line is read while its writer changes it.
fn note(noted: &[Noted; IN_FLIGHT_SHARDS], shard: usize, from: usize, to: usize) -> Option<u64> {
    // (`SeqCst`: of two writers that begin at once, one at least reads
    // the other's range.)
    noted[shard].0[0].store(from, Ordering::SeqCst);
    noted[shard].0[1].store(to, Ordering::SeqCst);
    let mut shared: Option<u64> = None;
    for (line, other) in noted.iter().enumerate() {
        if line == shard {
            continue;
        }
        let (a, b) = (other.0[0].load(Ordering::SeqCst), other.0[1].load(Ordering::SeqCst));
        let (lo, hi) = (from.max(a), to.min(b));
        if lo < hi {
            *shared.get_or_insert(0) += (hi - lo) as u64;
        }
    }
    shared
}

/// The writer on line `shard` is done ([`note`]).
fn unnote(noted: &[Noted; IN_FLIGHT_SHARDS], shard: usize) {
    noted[shard].0[1].store(0, Ordering::SeqCst);
    noted[shard].0[0].store(0, Ordering::SeqCst);
}

/// Where the writers outside the feed's lock note their ranges, and where
/// those that met another's are counted: the process's ([`NOTES`]), or a
/// test's own.
#[derive(Clone, Copy)]
struct Notes {
    lines: &'static [Noted; IN_FLIGHT_SHARDS],
    /// As [`OVERLAP`]: the writes that met another's range, and the bytes
    /// they shared.
    met: &'static [AtomicU64; 2],
}

static NOTES: Notes = Notes { lines: &NOTED, met: &OVERLAP };

impl Notes {
    /// This thread begins `[from, to)`: noted on its line, and counted if
    /// it meets a range another line holds ([`note`]). The answer is the
    /// line, for [`Notes::end`].
    fn begin(&self, from: usize, to: usize) -> usize {
        let shard = my_inflight_shard();
        if let Some(bytes) = note(self.lines, shard, from, to) {
            self.met[0].fetch_add(1, Ordering::Relaxed);
            self.met[1].fetch_add(bytes, Ordering::Relaxed);
        }
        shard
    }

    /// The writer on line `shard` is done.
    fn end(&self, shard: usize) {
        unnote(self.lines, shard);
    }
}

/// Since the last frame line: the nanoseconds the title's enqueues spent
/// in their announcements, on the thread that enqueues, and the bytes they
/// announced ([`enqueue_took`]).
static ENQUEUE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// One enqueue of the title's lists spent `ns` nanoseconds announcing
/// `bytes` bytes (its released and retired transient pages), on the thread
/// that enqueues: what the feed costs the thread the frame waits for,
/// fed by copies or written in place. The hooks tell it once per enqueue
/// that announced a range.
pub fn enqueue_took(ns: u64, bytes: u64) {
    ENQUEUE[0].fetch_add(ns, Ordering::Relaxed);
    ENQUEUE[1].fetch_add(bytes, Ordering::Relaxed);
    crate::submitpath::enqueue_ended();
}

pub(crate) fn trim_uploads(finished: u64, now: u64) {
    let released = match FEED.try_lock() {
        Ok(mut feed) => feed.staging.trim(finished, now),
        Err(_) => return,
    };
    if !released.is_empty() {
        tracing::debug!(arenas = released.len(), "fed graphics heap: released idle upload arenas");
    }
}

/// The heap's title range `[start, end)` once its card buffer is made (0, 0
/// before): asked with no lock. Set once, under the feed's lock.
static RANGE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether copies are queued (asked at every submission).
static QUEUED: AtomicBool = AtomicBool::new(false);

/// Since the last frame line: per [`Event`], ranges taken (their copies
/// queued, or written in place) and their bytes;
/// then ranges refused (in the card's own memory) and their bytes; ranges
/// dropped before the card buffer was made and their bytes; reads of title
/// memory that faulted and went through the kernel; nanoseconds the
/// feed's lock was held by announcements (summed per lock section: whole
/// microseconds per section would count most sections as 0).
static COUNTS: [AtomicU64; 2 * EVENTS + 6] = [const { AtomicU64::new(0) }; 2 * EVENTS + 6];
const REFUSED: usize = 2 * EVENTS;
const DROPPED: usize = 2 * EVENTS + 2;
const FAULTED: usize = 2 * EVENTS + 4;
const HELD_NS: usize = 2 * EVENTS + 5;

/// What a lock section's time counts for in [`HELD_NS`].
fn section_ns(held: std::time::Duration) -> u64 {
    held.as_nanos() as u64
}

/// For `crate::copyshare`'s line once a minute, from the counts of
/// [`line`]: the ranges taken at announcements over every [`Event`], their
/// bytes, and the nanoseconds the feed's lock was held.
fn fed_counts(c: &[u64; 2 * EVENTS + 6]) -> [u64; 3] {
    let taken = |i: usize| (0..EVENTS).map(|e| c[2 * e + i]).sum::<u64>();
    [taken(0), taken(1), c[HELD_NS]]
}

fn count(at: usize, n: u64) {
    COUNTS[at].fetch_add(n, Ordering::Relaxed);
}

/// One frame line's counts of the feed as `crate::copyshare`'s line takes
/// them (`Minute::fed`): the ranges taken, their bytes and the lock's time
/// ([`fed_counts`]), what was written in place ([`WROTE`]), the sends that
/// met a write in flight ([`MET`]), the waits for the lock ([`WAITED`]),
/// the enqueues' time ([`ENQUEUE`]), the writes into upload memory timed
/// ([`STAGED`]), the overlaps ([`OVERLAP`]) and the enqueue's batches
/// ([`BATCHES`]), each at its place.
fn fed_minute(
    counts: [u64; 3],
    wrote: [u64; 5],
    met: [u64; 3],
    waited: [u64; 4],
    enqueue: [u64; 2],
    staged: [u64; 2],
    overlap: [u64; 2],
    batches: [u64; 4],
) -> [u64; crate::copyshare::FED] {
    use crate::copyshare::{FED_ENQUEUE, FED_MET, FED_OVERLAP, FED_STAGED, FED_WAITED};
    let mut fed = [0; crate::copyshare::FED];
    fed[..3].copy_from_slice(&counts);
    fed[3..6].copy_from_slice(&wrote[..3]);
    fed[crate::copyshare::FED_TIMED..crate::copyshare::FED_TIMED + 2].copy_from_slice(&wrote[3..]);
    fed[FED_MET..FED_MET + 3].copy_from_slice(&met);
    fed[FED_STAGED..FED_STAGED + 2].copy_from_slice(&staged);
    fed[FED_OVERLAP..FED_OVERLAP + 2].copy_from_slice(&overlap);
    fed[crate::copyshare::FED_BATCHES..crate::copyshare::FED_BATCHES + 4].copy_from_slice(&batches);
    fed[FED_WAITED..FED_WAITED + 4].copy_from_slice(&waited);
    fed[FED_ENQUEUE..FED_ENQUEUE + 2].copy_from_slice(&enqueue);
    fed
}

/// Since the last frame line: ranges taken at announcements that were
/// written in place, and their bytes; ranges that did not lie in the
/// mapping (never expected: the mapping is the heap's size on 64 KiB).
/// Added when a section of the feed's lock ends ([`Held`], from
/// `Feed::wrote`). The first fill is not among them
/// ([`Feed::first_fill`]): it is no range taken at an announcement, and
/// these are read against those (`crate::copyshare`'s line: "written in
/// place: N of the ranges taken"). Then the bytes of the writes that were
/// timed (those of [`TIMED_LEAST`] bytes or more) and their nanoseconds.
static WROTE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// [`Mode::light`], set by [`fill`] before the heap's range is published:
/// the writers outside the feed's lock count in [`LIGHT_COUNTS`], and the
/// frame line adds what they counted to [`COUNTS`] and [`WROTE`].
static LIGHT: AtomicBool = AtomicBool::new(false);

/// The process's light counts ([`Light`]).
static LIGHT_COUNTS: Light = Light::new();

/// The stripes of a [`Light`] a thread can own, one bit each of
/// [`Light::claimed`]; one more is shared.
const LIGHT_STRIPES: usize = 64;
const _: () = assert!(LIGHT_STRIPES == u64::BITS as usize);

#[cfg(test)]
thread_local! {
    /// The looks for a free stripe this thread made ([`Light::claim`]).
    static CLAIMS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The places of a stripe: those of [`COUNTS`], then those of [`WROTE`]
/// from [`WROTE_AT`], as a batch's tally numbers them.
const PLACES: usize = WROTE_AT + 5;

/// One thread's counts, on lines no other thread's counts share (232 bytes
/// on 256).
#[repr(align(128))]
struct Stripe([AtomicU64; PLACES]);

/// `LEONIDA_FED_LIGHT_COUNTERS`: what the writers outside the feed's lock
/// count, each thread in a stripe of its own. The counts every writer
/// shares ([`COUNTS`], [`WROTE`]) take a locked add each, on lines every
/// announcing thread writes, four an announcement; a stripe has one writer
/// at a time, which adds with a plain load and store, and the reader only
/// loads. A thread claims a stripe at its first count and gives it back
/// when it ends ([`Owned`]); past [`LIGHT_STRIPES`] threads, the last
/// stripe is shared and counted with locked adds, as before. An
/// announcement's counts are made after its store fence; a batch's, piece
/// by piece while the batch is written, on the enqueueing thread (the
/// helper threads count nothing). The counts take no part in any order:
/// the writes in flight ([`IN_FLIGHT`]) and the store fence are what a
/// submission waits for, and stay as they were.
struct Light {
    /// [`LIGHT_STRIPES`] stripes a thread owns, then the shared one.
    stripes: [Stripe; LIGHT_STRIPES + 1],
    /// Bit `i`: a thread owns stripe `i`.
    claimed: AtomicU64,
    /// Stripes given back since the start: a thread that found none free
    /// looks again only once this has moved ([`Light::here`]).
    given: AtomicU64,
    /// The sums of the last take ([`Light::taken`]): the stripes are never
    /// cleared, since a reader that cleared one could lose a count its
    /// owner was adding.
    last: Mutex<[u64; PLACES]>,
}

impl Light {
    const fn new() -> Light {
        Light {
            stripes: [const { Stripe([const { AtomicU64::new(0) }; PLACES]) }; LIGHT_STRIPES + 1],
            claimed: AtomicU64::new(0),
            given: AtomicU64::new(0),
            last: Mutex::new([0; PLACES]),
        }
    }

    /// A stripe no thread owns, now claimed; [`LIGHT_STRIPES`] (the shared
    /// one) if every stripe is owned.
    fn claim(&self) -> usize {
        #[cfg(test)]
        CLAIMS.set(CLAIMS.get() + 1);
        let mut map = self.claimed.load(Ordering::Relaxed);
        while map != u64::MAX {
            let i = (!map).trailing_zeros() as usize;
            // (`Acquire`: the last owner's counts, given back with
            // `Release`, are seen before this thread adds to them.)
            match self.claimed.compare_exchange_weak(map, map | 1 << i, Ordering::Acquire, Ordering::Relaxed) {
                Ok(_) => return i,
                Err(now) => map = now,
            }
        }
        LIGHT_STRIPES
    }

    /// Stripe `i`'s owner gives it back, its counts kept.
    fn give_back(&self, i: usize) {
        self.claimed.fetch_and(!(1u64 << i), Ordering::Release);
        // (After the bit: a thread that finds this count moved, with
        // `Acquire`, finds the bit cleared.)
        self.given.fetch_add(1, Ordering::Release);
    }

    /// Where this thread counts: the stripe it owns, claimed at its first
    /// count; the shared one if none is free, if the thread is ending, or
    /// if it owns one of another `Light` (tests). A thread that found none
    /// free looks again only once a stripe has been given back since, not
    /// at each count.
    #[inline]
    fn here(&'static self) -> Here {
        let i = OWNED
            .try_with(|owned| match owned.0.get() {
                Some((light, i, given)) if std::ptr::eq(light, self) => {
                    if i < LIGHT_STRIPES || self.given.load(Ordering::Acquire) == given { i } else { self.claimed_for(owned) }
                }
                Some(_) => LIGHT_STRIPES,
                None => self.claimed_for(owned),
            })
            .unwrap_or(LIGHT_STRIPES);
        Here { stripe: &self.stripes[i], owned: i < LIGHT_STRIPES }
    }

    /// A stripe claimed for this thread, or [`LIGHT_STRIPES`] if none is
    /// free, kept in `owned` with the give-backs counted before the look.
    #[cold]
    fn claimed_for(&'static self, owned: &Owned) -> usize {
        let given = self.given.load(Ordering::Acquire);
        let i = self.claim();
        owned.0.set(Some((self, i, given)));
        i
    }

    /// What was counted since the last take, at each place: the sum of
    /// every stripe, the shared one too, less the sum the last take found.
    /// Each stripe only grows, so no sum is below the one before.
    fn taken(&self) -> [u64; PLACES] {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let mut sum = [0u64; PLACES];
        for stripe in &self.stripes {
            for (sum, count) in sum.iter_mut().zip(&stripe.0) {
                *sum = sum.wrapping_add(count.load(Ordering::Relaxed));
            }
        }
        let taken = std::array::from_fn(|i| sum[i].wrapping_sub(last[i]));
        *last = sum;
        taken
    }
}

/// The stripe this thread owns in a [`Light`], given back when the thread
/// ends; or [`LIGHT_STRIPES`] when it found none free, with the count of
/// stripes given back at that look ([`Light::here`]).
struct Owned(std::cell::Cell<Option<(&'static Light, usize, u64)>>);

impl Drop for Owned {
    fn drop(&mut self) {
        if let Some((light, i, _)) = self.0.take()
            && i < LIGHT_STRIPES
        {
            light.give_back(i);
        }
    }
}

thread_local! {
    static OWNED: Owned = const { Owned(std::cell::Cell::new(None)) };
}

/// Where a thread counts in a [`Light`] ([`Light::here`]).
#[derive(Clone, Copy)]
struct Here {
    stripe: &'static Stripe,
    /// The thread owns the stripe: it is its one writer.
    owned: bool,
}

impl Here {
    /// `n` added at place `at` ([`PLACES`]).
    #[inline]
    fn add(self, at: usize, n: u64) {
        let c = &self.stripe.0[at];
        if self.owned {
            c.store(c.load(Ordering::Relaxed).wrapping_add(n), Ordering::Relaxed);
        } else {
            c.fetch_add(n, Ordering::Relaxed);
        }
    }
}

/// `n` counted at `at` (a place of [`COUNTS`], or of [`WROTE`] from
/// [`WROTE_AT`]) by a writer outside the feed's lock: in the counts every
/// writer shares, or with `LEONIDA_FED_LIGHT_COUNTERS` in its stripe
/// `here`.
#[inline]
fn tally_into(here: Option<Here>, at: usize, n: u64) {
    if let Some(here) = here {
        here.add(at, n);
    } else if at >= WROTE_AT {
        WROTE[at - WROTE_AT].fetch_add(n, Ordering::Relaxed);
    } else {
        count(at, n);
    }
}

/// The light counters' state, for the copy queue's minute line: the
/// stripes owned now, and the writes in place counted since the start on
/// stripes of their threads' own and on the shared one (the place
/// [`WROTE_AT`], what "written in place" counts). A run can tell from it
/// that the light path ran, and how much of it went to the shared stripe.
fn light_line_of(light: &Light) -> String {
    let owned = light.claimed.load(Ordering::Relaxed).count_ones();
    let writes = |stripes: &[Stripe]| stripes.iter().fold(0u64, |sum, s| sum.wrapping_add(s.0[WROTE_AT].load(Ordering::Relaxed)));
    format!(
        "the fed heap's light counters (LEONIDA_FED_LIGHT_COUNTERS): {owned} of {LIGHT_STRIPES} stripes owned; writes in place since \
         the start on own stripes {}, on the shared one {}",
        writes(&light.stripes[..LIGHT_STRIPES]),
        writes(&light.stripes[LIGHT_STRIPES..]),
    )
}

/// [`light_line_of`] of the process's light counts where the switch is in
/// force (`crate::copyshare`'s minute line, after the switches in force);
/// nothing where it is not.
pub(crate) fn light_line() -> Option<String> {
    LIGHT.load(Ordering::Relaxed).then(|| light_line_of(&LIGHT_COUNTS))
}

/// The frame line's counts `c` ([`COUNTS`]) and `wrote` ([`WROTE`]), taken
/// from the counts every writer shares, with what `light` counted since the
/// last line added at each place.
fn with_light(light: &Light, mut c: [u64; 2 * EVENTS + 6], mut wrote: [u64; 5]) -> ([u64; 2 * EVENTS + 6], [u64; 5]) {
    let taken = light.taken();
    for (count, light) in c.iter_mut().zip(&taken[..WROTE_AT]) {
        *count += light;
    }
    for (count, light) in wrote.iter_mut().zip(&taken[WROTE_AT..]) {
        *count += light;
    }
    (c, wrote)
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
    if crate::safecopy::copy_known(src as *const u8, dst, len) {
        return;
    }
    count(FAULTED, 1);
    // SAFETY: `dst` is mapped upload memory of `len` bytes, written only
    // by this thread: under the feed's lock, or after it as the one writer
    // of a piece it reserved under it ([`Feed::reserve`]).
    let into = unsafe { std::slice::from_raw_parts_mut(dst, len) };
    if !crate::host::read_title(src as *const u8, into) {
        into.fill(0);
    }
}

/// A piece of upload memory reserved under the feed's lock
/// ([`Feed::reserve`]): `len` bytes of title memory at `src` to write to
/// `dst` once the lock is let go. Adapted from a GPL-3.0-or-later port
/// (see docs/credits.md).
#[derive(Clone, Copy)]
struct Take {
    src: usize,
    dst: *mut u8,
    len: usize,
}

impl Take {
    #[inline]
    fn run(self) {
        take(self.src, self.dst, self.len);
    }
}

#[cfg(test)]
thread_local! {
    /// How many [`Takes`] this thread made.
    static TAKES_MADE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The pieces one section of the lock reserved, in order: eight in place,
/// so that a section allocates nothing in the common case, the rest
/// spilled.
struct Takes {
    inline: [Take; 8],
    len: usize,
    spill: Vec<Take>,
}

impl Takes {
    #[inline]
    fn new() -> Takes {
        #[cfg(test)]
        TAKES_MADE.set(TAKES_MADE.get() + 1);
        Takes { inline: [Take { src: 0, dst: std::ptr::null_mut(), len: 0 }; 8], len: 0, spill: Vec::new() }
    }

    #[inline]
    fn push(&mut self, take: Take) {
        if self.len < self.inline.len() {
            self.inline[self.len] = take;
            self.len += 1;
        } else {
            self.spill.push(take);
        }
    }

    /// Each piece written, in order. The answer is what was timed: the
    /// bytes of the writes of [`TIMED_LEAST`] bytes or more and their
    /// nanoseconds.
    fn run(&self) -> [u64; 2] {
        let mut timed = [0u64; 2];
        for &take in self.inline[..self.len].iter().chain(&self.spill) {
            if take.len >= TIMED_LEAST {
                let began = std::time::Instant::now();
                take.run();
                timed[0] += take.len as u64;
                timed[1] += began.elapsed().as_nanos() as u64;
            } else {
                take.run();
            }
        }
        timed
    }
}

/// Whether a consecutive queued copy `(arena, offset, at, len)` from the same
/// staging arena buffer can be coalesced into the previous entry `(prev_arena,
/// prev_offset, prev_at, prev_len, prev_pieces)` without introducing any gap.
#[inline]
fn can_coalesce_span(
    prev_arena: Option<usize>,
    prev_offset: u64,
    prev_at: u64,
    prev_len: u64,
    prev_pieces: u32,
    arena: Option<usize>,
    offset: u64,
    at: u64,
    len: u64,
) -> Option<u64> {
    if arena.is_some()
        && prev_arena == arena
        && prev_offset.checked_add(prev_len) == Some(offset)
        && prev_at.checked_add(prev_len) == Some(at)
        && prev_pieces < u32::MAX
    {
        prev_len.checked_add(len)
    } else {
        None
    }
}

/// The most bytes of a range that is gathered ([`Gather`]); a longer one
/// is queued as before, behind what was gathered ahead of it.
const GATHER_MOST: usize = 4096;

/// The gathered bytes at which an announcement queues them
/// ([`Feed::flush_gathered`]); every send queues the rest.
const GATHER_FLUSH: usize = 1 << 20;

/// Whether short ranges are gathered (`LEONIDA_FED_GATHER`): decided at the
/// first fill ([`fill`]).
static GATHERING: AtomicBool = AtomicBool::new(false);

/// Since the last frame line: the ranges gathered and their bytes, the
/// copies queued for them, the times they were queued, and those times
/// that stopped short for upload memory not yet made (what was not queued
/// stays gathered).
static GATHERED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// One range gathered: where it goes in the card buffer, its bytes, and
/// where they are in [`Gather::bytes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Gathered {
    at: usize,
    len: usize,
    off: usize,
}

/// Gathered ranges that touch or overlap in the card buffer, `[from, to)`
/// there: those of [`Gather::order`]`[lo..hi]`. One copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GatherRun {
    from: usize,
    to: usize,
    lo: usize,
    hi: usize,
}

/// The short ranges of the heap taken under the feed's lock into the PC's
/// own memory, in the order they were taken (`LEONIDA_FED_GATHER`). They
/// are queued as one copy for each [`GatherRun`]: where two overlap, the later
/// one's bytes are the run's, as two copies queued one after the other
/// land. A run is ranges that touch: no byte goes up that no range took.
struct Gather {
    writes: Vec<Gathered>,
    bytes: Vec<u8>,
    /// Kept from one queuing to the next: the ranges by where they go, the
    /// runs, and a run's bytes put together.
    order: Vec<usize>,
    runs: Vec<GatherRun>,
    block: Vec<u8>,
}

impl Gather {
    const fn new() -> Gather {
        Gather { writes: Vec::new(), bytes: Vec::new(), order: Vec::new(), runs: Vec::new(), block: Vec::new() }
    }

    fn is_empty(&self) -> bool {
        self.writes.is_empty()
    }

    /// `len` bytes of title memory at `src`, bound for `at` in the card
    /// buffer, taken now.
    fn take(&mut self, at: usize, src: usize, len: usize) {
        if len == 0 {
            return;
        }
        let off = self.bytes.len();
        self.bytes.resize(off + len, 0);
        take(src, self.bytes[off..].as_mut_ptr(), len);
        self.writes.push(Gathered { at, len, off });
    }

    /// Each run's bytes to `send(at, bytes)`, by where they go. `Ok`: how
    /// many runs went, and nothing is left. `Err`: those that went before
    /// the one `send` refused, and what it said; the ranges of that run
    /// and the runs after it stay gathered, in the order they were taken.
    fn flush<E>(&mut self, mut send: impl FnMut(usize, &[u8]) -> Result<(), E>) -> Result<usize, (usize, E)> {
        if self.writes.is_empty() {
            return Ok(0);
        }
        runs_of(&self.writes, &mut self.order, &mut self.runs);
        for k in 0..self.runs.len() {
            let run = self.runs[k];
            let sent = if run.hi - run.lo == 1 {
                let w = self.writes[self.order[run.lo]];
                send(run.from, &self.bytes[w.off..w.off + w.len])
            } else {
                // In the order taken: a later range's bytes over an
                // earlier one's.
                self.order[run.lo..run.hi].sort_unstable();
                self.block.clear();
                self.block.resize(run.to - run.from, 0);
                for &i in &self.order[run.lo..run.hi] {
                    let w = self.writes[i];
                    self.block[w.at - run.from..w.at - run.from + w.len].copy_from_slice(&self.bytes[w.off..w.off + w.len]);
                }
                send(run.from, &self.block)
            };
            if let Err(e) = sent {
                self.keep_from(k);
                return Err((k, e));
            }
        }
        let runs = self.runs.len();
        self.writes.clear();
        self.bytes.clear();
        Ok(runs)
    }

    /// Only the ranges of run `k` and the runs after it stay, in the order
    /// they were taken.
    fn keep_from(&mut self, k: usize) {
        let mut kept = self.order[self.runs[k].lo..].to_vec();
        kept.sort_unstable();
        let mut bytes = Vec::with_capacity(kept.iter().map(|&i| self.writes[i].len).sum());
        let mut writes = Vec::with_capacity(kept.len());
        for i in kept {
            let w = self.writes[i];
            writes.push(Gathered { at: w.at, len: w.len, off: bytes.len() });
            bytes.extend_from_slice(&self.bytes[w.off..w.off + w.len]);
        }
        (self.writes, self.bytes) = (writes, bytes);
    }
}

/// The runs of `writes` ([`GatherRun`]): `order` is their indices by where they
/// go, those that go to one place in the order taken; a range joins the
/// run before it where it begins at or before that run's end.
fn runs_of(writes: &[Gathered], order: &mut Vec<usize>, runs: &mut Vec<GatherRun>) {
    order.clear();
    order.extend(0..writes.len());
    order.sort_by_key(|&i| writes[i].at);
    runs.clear();
    for (k, &i) in order.iter().enumerate() {
        let w = writes[i];
        match runs.last_mut() {
            Some(run) if w.at <= run.to => {
                run.to = run.to.max(w.at + w.len);
                run.hi = k + 1;
            }
            _ => runs.push(GatherRun { from: w.at, to: w.at + w.len, lo: k, hi: k + 1 }),
        }
    }
}

impl Feed {
    /// The ranges gathered so far into the queue ([`Gather`]): upload
    /// memory cut for each run, from `made` first, the run's bytes written
    /// there and its copy queued. `Err`: a run wants upload memory not yet
    /// made; the runs before it are queued, it and the rest stay gathered.
    fn flush_gathered(&mut self, made: &mut Option<Made>) -> Result<(), Want> {
        let Some(mut gather) = self.gather.take() else { return Ok(()) };
        if gather.is_empty() {
            self.gather = Some(gather);
            return Ok(());
        }
        let result = gather.flush(|at, bytes| {
            let Piece { buffer, offset, data, arena } = self.staging.cut_from(bytes.len() as u64, made)?;
            // SAFETY: `data` is mapped upload memory of `bytes.len()`
            // bytes, written by this section of the feed's lock alone.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len()) };
            self.push_queued(buffer, offset, arena, at as u64, bytes.len() as u64);
            Ok(())
        });
        self.gather = Some(gather);
        GATHERED[3].fetch_add(1, Ordering::Relaxed);
        match result {
            Ok(runs) => {
                GATHERED[2].fetch_add(runs as u64, Ordering::Relaxed);
                Ok(())
            }
            Err((runs, want)) => {
                GATHERED[2].fetch_add(runs as u64, Ordering::Relaxed);
                GATHERED[4].fetch_add(1, Ordering::Relaxed);
                Err(want)
            }
        }
    }
}

/// Before a send takes the queue (`LEONIDA_FED_GATHER`): the ranges
/// gathered so far are queued, upload memory made for them with the lock
/// let go where they want some, so that every range announced before the
/// send goes with it. A range announced after this goes with it where the
/// send's own section of the lock queues it ([`drained`]), else with the
/// next send.
fn gathered_out(lock: &'static Mutex<Feed>, make: impl Fn(Want) -> Option<Made>) {
    let mut made: Option<Made> = None;
    loop {
        let mut feed = Held(lock.lock().unwrap_or_else(|e| e.into_inner()));
        let result = feed.flush_gathered(&mut made);
        drop(feed);
        drop(made.take());
        let Err(want) = result else { return };
        match make(want) {
            Some(m) => made = Some(m),
            None => {
                no_upload_memory();
                return;
            }
        }
    }
}

/// The frame line's words for the gathered ranges ([`GATHERED`]), per
/// frame; empty where none were gathered.
fn gathered_line(frames: f64) -> String {
    let g = GATHERED.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    if g[0] == 0 && g[3] == 0 {
        return String::new();
    }
    let n = |v: u64| v as f64 / frames;
    format!(
        "the fed graphics heap's short ranges gathered (LEONIDA_FED_GATHER) per frame: {:.1} ranges ({:.2} MB) gathered, \
         {:.1} copies queued for them, {:.1} copies fewer than one a range, queued {:.2} times, {:.2} of them stopped \
         short for upload memory not yet made",
        n(g[0]),
        g[1] as f64 / 1e6 / frames,
        n(g[2]),
        n(g[0].saturating_sub(g[2])),
        n(g[3]),
        n(g[4]),
    )
}

impl Feed {
    /// Appends a queued copy, coalescing with the previous entry when both
    /// come from the same staging arena and touch contiguously in both upload
    /// offset and card-buffer destination.
    fn push_queued(&mut self, buffer: ID3D12Resource, offset: u64, arena: Option<usize>, at: u64, len: u64) {
        if let Some(prev) = self.queued.last_mut()
            && prev.buffer == buffer
            && let Some(merged_len) =
                can_coalesce_span(prev.arena, prev.offset, prev.at, prev.len, prev.pieces, arena, offset, at, len)
        {
            prev.len = merged_len;
            prev.pieces += 1;
            return;
        }
        let was_empty = self.queued.is_empty();
        self.queued.push(Queued { buffer, offset, arena, at, len, pieces: 1 });
        if was_empty {
            QUEUED.store(true, Ordering::Release);
        }
    }

    /// Title bytes `[from, to)` of the heap into upload memory, and their
    /// copy queued, in this one section of the feed's lock. `made`: upload
    /// memory made for this range's [`Want`] with the lock let go, taken
    /// first; what of it is not used stays there for the caller to drop
    /// with the lock let go. `Err`: the range needs upload memory not yet
    /// made, and nothing was taken or queued.
    ///
    /// With the card buffer in card memory the CPU maps ([`Feed::inplace`],
    /// `LEONIDA_FED_INPLACE`) the bytes are written there instead, in the
    /// same section of the lock: no upload memory is cut, nothing is queued
    /// and the answer is always `Ok`.
    fn queue_timed(&mut self, start: usize, from: usize, to: usize, made: &mut Option<Made>) -> Result<(), Want> {
        if self.changed.is_none() || !crate::fedchanged::timed(from, to) {
            return self.queue(start, from, to, made);
        }
        // The long write-back with `LEONIDA_FED_CHANGED`: timed whole,
        // whichever way it goes.
        let began = std::time::Instant::now();
        let answer = self.queue(start, from, to, made);
        if let Some(changed) = &mut self.changed {
            match answer {
                Ok(()) => changed.took(began.elapsed()),
                Err(_) => changed.stopped(began.elapsed()),
            }
        }
        answer
    }

    /// [`Feed::queue_timed`], not timed.
    fn queue(&mut self, start: usize, from: usize, to: usize, made: &mut Option<Made>) -> Result<(), Want> {
        #[cfg(feature = "diagnostics")]
        self.note_rewrite(start, from, to);
        if self.inplace.is_some() {
            self.write_in_place(start, from, to);
            return Ok(());
        }
        if self.changed.is_some() && self.queue_changed(start, from, to, made)? {
            return Ok(());
        }
        let len = (to - from) as u64;
        if let Some(gather) = &mut self.gather {
            if to - from <= GATHER_MOST {
                if gather.is_empty() {
                    QUEUED.store(true, Ordering::Release);
                }
                gather.take(from - start, from, to - from);
                GATHERED[0].fetch_add(1, Ordering::Relaxed);
                GATHERED[1].fetch_add(len, Ordering::Relaxed);
                if gather.bytes.len() >= GATHER_FLUSH {
                    // Where that wants upload memory not yet made, they
                    // stay gathered: a send makes it.
                    let _ = self.flush_gathered(made);
                }
                return Ok(());
            }
            // Queued behind the ranges gathered before it.
            self.flush_gathered(made)?;
        }
        let Piece { buffer, offset, data, arena } = self.staging.cut_from(len, made)?;
        // With the check: taken into the model, and from there into the
        // upload memory (write-combined: not read back).
        #[cfg(feature = "diagnostics")]
        if let Some(model) = &mut self.model {
            let beside = &mut model[from - start..to - start];
            take(from, beside.as_mut_ptr(), to - from);
            // SAFETY: `data` is mapped upload memory of `to - from` bytes,
            // apart from the model.
            unsafe { std::ptr::copy_nonoverlapping(beside.as_ptr(), data, to - from) };
            self.push_queued(buffer, offset, arena, (from - start) as u64, len);
            return Ok(());
        }
        take(from, data, to - from);
        self.push_queued(buffer, offset, arena, (from - start) as u64, len);
        Ok(())
    }

    /// `[from, to)` queued by what changed in it, where it is the title's
    /// long write-back and what the card holds of it is known
    /// (`crate::fedchanged`). `false`: nothing was queued that the whole
    /// range, queued now as any other, does not cover. `Err` as
    /// [`Feed::queue`], asked again from `from`: what was queued before it is
    /// alike by then.
    fn queue_changed(&mut self, start: usize, from: usize, to: usize, made: &mut Option<Made>) -> Result<bool, Want> {
        use crate::fedchanged::Way;
        let Some(mut changed) = self.changed.take() else { return Ok(false) };
        let answer = (|| match changed.announced(from, to, made.is_some()) {
            Way::AsBefore => Ok(false),
            Way::Whole => {
                let Piece { buffer, offset, data, arena } = self.staging.cut_from((to - from) as u64, made)?;
                let Some(bytes) = changed.whole() else {
                    // The piece is cut: it takes the bytes as before.
                    take(from, data, to - from);
                    self.push_queued(buffer, offset, arena, (from - start) as u64, (to - from) as u64);
                    return Ok(true);
                };
                // SAFETY: `data` is mapped upload memory of that many bytes,
                // apart from the model.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len()) };
                self.push_queued(buffer, offset, arena, (from - start) as u64, (to - from) as u64);
                changed.sent_whole();
                Ok(true)
            }
            Way::Changed => {
                let mut at = 0;
                loop {
                    let (a, b) = match changed.next(at) {
                        Ok(Some(run)) => run,
                        Ok(None) => break,
                        Err(()) => return Ok(false),
                    };
                    let Piece { buffer, offset, data, arena } = self.staging.cut_from((b - a) as u64, made)?;
                    let Some(bytes) = changed.take(a, b) else {
                        take(from + a, data, b - a);
                        self.push_queued(buffer, offset, arena, (from + a - start) as u64, (b - a) as u64);
                        return Ok(false);
                    };
                    // SAFETY: as above.
                    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len()) };
                    self.push_queued(buffer, offset, arena, (from + a - start) as u64, (b - a) as u64);
                    at = b;
                }
                changed.sent_changed();
                Ok(true)
            }
        })();
        self.changed = Some(changed);
        answer
    }

    /// Upload memory for title bytes `[from, to)` of the heap, and their
    /// copy queued, in this one section of the feed's lock; the bytes are
    /// not taken: the answer is the write to make once the lock is let go
    /// ([`Take::run`]), by a caller that is in the count of writes in
    /// flight until it has made it ([`written_into`]). `made` and `Err` as
    /// [`Feed::queue`]. Fed by copies and without the check only: the model
    /// and the mapping have their writer under the lock.
    fn reserve(&mut self, start: usize, from: usize, to: usize, made: &mut Option<Made>) -> Result<Take, Want> {
        let len = (to - from) as u64;
        let Piece { buffer, offset, data, arena } = self.staging.cut_from(len, made)?;
        self.push_queued(buffer, offset, arena, (from - start) as u64, len);
        Ok(Take { src: from, dst: data, len: to - from })
    }

    /// Whether the check keeps a model of what went up (diagnostics
    /// builds, `LEONIDA_HEAP_CHECK=1`).
    fn checking(&self) -> bool {
        #[cfg(feature = "diagnostics")]
        {
            self.model.is_some()
        }
        #[cfg(not(feature = "diagnostics"))]
        {
            false
        }
    }

    /// The first fill: the heap's whole range `[start, end)`, as
    /// [`Feed::queue`] takes a range. The answer is what of it was written
    /// in place (ranges, bytes, ranges outside the mapping, and what of it
    /// was timed), taken out of
    /// this lock section's counts: the fill is no range taken at an
    /// announcement, and [`WROTE`] is read against those.
    fn first_fill(&mut self, start: usize, end: usize, made: &mut Option<Made>) -> Result<[u64; 5], Want> {
        self.queue(start, start, end, made)?;
        Ok(std::mem::take(&mut self.wrote))
    }

    /// With the check, before `[from, to)` goes up: the bytes about to go
    /// up against the model (what the card holds), over the pages lists in
    /// flight read ([`InFlight`]). The title's bytes are taken into a
    /// buffer the feed keeps (`Feed::census`): this runs under the feed's
    /// lock at every announced range while a read is noted, and a buffer
    /// made each time would add its making to the lock's time, which a
    /// release build does not have.
    #[cfg(feature = "diagnostics")]
    fn note_rewrite(&mut self, start: usize, from: usize, to: usize) {
        let Feed { model: Some(model), inflight, census, .. } = self else { return };
        inflight.landed(crate::host::finished());
        REWRITTEN[2].fetch_add(std::mem::take(&mut inflight.full), Ordering::Relaxed);
        if inflight.noted.is_empty() {
            return;
        }
        if census.len() < to - from {
            census.resize(to - from, 0);
        }
        let now = &mut census[..to - from];
        if !crate::safecopy::copy_known(from as *const u8, now.as_mut_ptr(), to - from)
            && !crate::host::read_title(from as *const u8, now)
        {
            return;
        }
        let changed = inflight.rewritten(from - start, &model[from - start..to - start], &now);
        if changed > 0 {
            REWRITTEN[0].fetch_add(1, Ordering::Relaxed);
            REWRITTEN[1].fetch_add(changed, Ordering::Relaxed);
        }
    }

    /// Title bytes `[from, to)` of the heap straight into the card buffer's
    /// mapping, in this section of the feed's lock: no upload memory, no
    /// copy queued. With the check they go through the model, as they go
    /// through it into upload memory: the mapping is never read. Nothing
    /// without a mapping ([`Feed::inplace`]).
    fn write_in_place(&mut self, start: usize, from: usize, to: usize) {
        use crate::cardwrite::Wrote;
        let Some(card) = &self.inplace else { return };
        let (at, len) = (from - start, to - from);
        self.unfenced = true;
        // In the count of writes in flight from the section's first write
        // ([`Held`] takes it out once it has fenced).
        if self.entered.is_none() {
            self.entered = Some(IN_FLIGHT.enter());
        }
        #[cfg(feature = "diagnostics")]
        if let Some(model) = &mut self.model {
            let beside = &mut model[at..at + len];
            take(from, beside.as_mut_ptr(), len);
            let wrote = card.write(at, beside);
            self.wrote[if wrote { 0 } else { 2 }] += 1;
            self.wrote[1] += if wrote { len as u64 } else { 0 };
            return;
        }
        // The bus write alone is timed, where it is long enough for two
        // clock reads not to weigh on it.
        let began = (len >= TIMED_LEAST).then(std::time::Instant::now);
        let wrote = if self.wide { card.write_known_wide(at, from, len) } else { card.write_known(at, from, len) };
        let took = began.map(|began| began.elapsed().as_nanos() as u64);
        match wrote {
            Wrote::Outside => {
                self.wrote[2] += 1;
            }
            wrote => {
                if wrote != Wrote::Whole {
                    count(FAULTED, 1);
                }
                self.wrote[0] += 1;
                self.wrote[1] += len as u64;
                if let Some(took) = took {
                    self.wrote[3] += len as u64;
                    self.wrote[4] += took.max(1);
                }
            }
        }
    }
}

/// Ranges the title announced, `[from, to)`, whose bytes did not go up for want of upload memory ([`missed`]).
static MISSED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// Whether [`MISSED`] has any.
static ANY_MISSED: AtomicBool = AtomicBool::new(false);

/// `LEONIDA_FED_MISSED_AGAIN` (on; read once): what did not go up is announced again at the frame heaps' next flip.
fn missed_again() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_FED_MISSED_AGAIN"))
}

/// The announced `[from, to)` did not go up: Windows had no upload memory for it. The title announces much of the heap
/// once, a material's constants and an object's record as it writes them, so the card would keep the bytes from before
/// until the title loads the object again. Counted, and said at 1, 2, 4, 8 ... Called with no lock held.
#[cold]
fn missed(from: usize, to: usize) {
    static TIMES: AtomicU64 = AtomicU64::new(0);
    let n = TIMES.fetch_add(1, Ordering::Relaxed) + 1;
    let again = missed_again();
    if n.is_power_of_two() {
        tracing::warn!(
            n,
            bytes = to - from,
            again,
            "the fed graphics heap: no upload memory, a range did not go up (said at 1, 2, 4, 8 ...; again: it is \
             tried at every frame until it does, LEONIDA_FED_MISSED_AGAIN)"
        );
    }
    if again {
        MISSED.lock().unwrap_or_else(|e| e.into_inner()).push((from, to));
        ANY_MISSED.store(true, Ordering::Release);
    }
}

/// The ranges of [`MISSED`] announced once more, each with the bytes title memory holds now: what a console's card would
/// read there. While there is still no memory for one, it and those behind it wait for the next frame.
fn announce_missed(missed: &Mutex<Vec<(usize, usize)>>, any: &AtomicBool, mut announce: impl FnMut(usize, usize)) {
    if !any.swap(false, Ordering::AcqRel) {
        return;
    }
    let ranges = std::mem::take(&mut *missed.lock().unwrap_or_else(|e| e.into_inner()));
    let mut ranges = crate::shadow::joined(ranges).into_iter();
    for (from, to) in ranges.by_ref() {
        announce(from, to);
        // (Noted again by its own announcement.)
        if any.load(Ordering::Acquire) {
            break;
        }
    }
    missed.lock().unwrap_or_else(|e| e.into_inner()).extend(ranges);
}

/// No upload memory could be made for a range of the heap: it did not go
/// up (said once). Its bytes stay gathered for the next send, or the heap is not fed.
fn no_upload_memory() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::warn!("the fed graphics heap: no upload memory; a range did not go up (said once)"));
}

/// How the heap is fed, for the line said when its card buffer is made.
fn fed_words(in_place: bool) -> &'static str {
    if in_place {
        "one buffer in card memory the CPU maps, written in place from title memory at the title's announcements \
         (LEONIDA_FED_INPLACE): no upload memory, no copy, no wait for the copy queue on its account"
    } else {
        "one buffer in the card's memory, fed from title memory at the title's announcements through the copy queue"
    }
}

/// What `Shadow::inplace` asks for: made by the first fill and nowhere
/// else (the field is private to this file), so that the fed copy's
/// mapping has one writer, the feed.
pub(crate) struct FirstFill(());

/// The fed heap `shadow` (`Shadow::fed`) is made: it is registered, and its
/// whole range goes up from title memory, under the feed's lock (an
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
        let mut feed = feed();
        if feed.heap.is_some() {
            drop(feed);
            drop(made);
            return false;
        }
        #[cfg(feature = "diagnostics")]
        if check_on() {
            feed.model = Some(vec![0; end - start]);
        }
        // In card memory the CPU maps: the first fill is written there too.
        feed.inplace = shadow.inplace(&FirstFill(())).cloned();
        let in_place = feed.inplace.is_some();
        let filled = match feed.first_fill(start, end, &mut made) {
            Ok(filled) => {
                crate::fedsame::filled(start, end);
                filled
            }
            Err(want) => {
                #[cfg(feature = "diagnostics")]
                {
                    feed.model = None;
                }
                drop(feed);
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
        };
        #[cfg(feature = "diagnostics")]
        if check_on() {
            tracing::debug!(
                "the fed graphics heap's check (LEONIDA_HEAP_CHECK=1): title memory against what went up, at each flip and at \
                 each list's submission over the ranges its binds read"
            );
        }
        let asked = Asked {
            stage_unlocked: crate::perf_flags::fed_stage_unlocked(),
            wait: crate::perf_flags::fed_inplace_wait(),
            unlocked: crate::perf_flags::fed_inplace_unlocked(),
            helpers: crate::perf_flags::fed_inplace_helpers(),
            avx2: crate::perf_flags::fed_inplace_avx2(),
            has_avx2: has_avx2(),
            light: crate::perf_flags::fed_light_counters(),
        };
        let mode = mode_of(in_place, feed.checking(), asked);
        let gather_asked = crate::perf_flags::fed_gather();
        let gather = gather_asked && !in_place && !mode.stage_unlocked && !feed.checking();
        if gather {
            feed.gather = Some(Gather::new());
        } else if gather_asked {
            tracing::info!(
                "the fed graphics heap: short ranges gathered (LEONIDA_FED_GATHER) only where it is fed by copies under the \
                 feed's lock, without LEONIDA_FED_STAGE_UNLOCKED and the heap check: not in force"
            );
        }
        GATHERING.store(gather, Ordering::Release);
        let changed = crate::perf_flags::fed_changed();
        if changed != crate::perf_flags::FedChanged::Off {
            if in_place || mode.stage_unlocked || gather || feed.checking() {
                tracing::info!(
                    "the fed graphics heap: its long write-back by what changed (LEONIDA_FED_CHANGED) only where it is fed by copies \
                     under the feed's lock, without LEONIDA_FED_STAGE_UNLOCKED, LEONIDA_FED_GATHER and the heap check: not in force"
                );
            } else {
                feed.changed = Some(crate::fedchanged::Changed::new(changed == crate::perf_flags::FedChanged::Look));
            }
        }
        STAGE_UNLOCKED.store(mode.stage_unlocked, Ordering::Release);
        IN_PLACE.store(in_place, Ordering::Release);
        WAIT.store(mode.wait, Ordering::Release);
        HELPERS.store(mode.helpers, Ordering::Release);
        WIDE.store(mode.wide, Ordering::Release);
        LIGHT.store(mode.light, Ordering::Release);
        feed.wide = mode.wide;
        if asked.avx2 && in_place && !mode.wide {
            tracing::info!("the fed graphics heap: the wide copy is on (LEONIDA_FED_INPLACE_AVX2) and the processor has no AVX2: not in force");
        }
        if asked.light && !mode.light {
            tracing::info!(
                "the fed graphics heap: the light counters (LEONIDA_FED_LIGHT_COUNTERS) only where it is written in place with no \
                 lock of the feed's (LEONIDA_FED_INPLACE_UNLOCKED or LEONIDA_FED_INPLACE_HELPERS, without the heap check): not in force"
            );
        }
        // The announcing threads' clone of the mapping, written out here
        // and nowhere else; the card's own ranges as they are, first.
        if mode.unlocked
            && let Some(card) = &feed.inplace
        {
            cards_published(&feed.cards_own);
            let _ = UNLOCKED.set(card.clone());
        }
        feed.heap = Some(Heap { start, end, shadow: shadow.clone() });
        // (Before the range: a caller that finds the range finds the copy.)
        let _ = FED.set(shadow.clone());
        RANGE[0].store(start as u64, Ordering::Release);
        RANGE[1].store(end as u64, Ordering::Release);
        drop(feed);
        drop(made);
        tracing::info!(
            "the title's graphics heap {start:#x}+{len:#x}: {}; nothing compared, nothing fetched back, no guards",
            fed_words(in_place)
        );
        if filled[2] > 0 {
            tracing::warn!(
                "the fed graphics heap: its first fill did not lie in its card buffer's mapping ({} of {len:#x} bytes written in \
                 place): the card buffer holds zeros until the title announces its ranges",
                filled[1]
            );
        }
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

/// The card's address of the card buffer, and its bytes.
pub(crate) fn card_place() -> Option<(u64, u64)> {
    static PLACE: OnceLock<(u64, u64)> = OnceLock::new();
    if let Some(&place) = PLACE.get() {
        return Some(place);
    }
    let (buffer, _, len) = card_buffer()?;
    // SAFETY: a live buffer, never let go.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() };
    Some(*PLACE.get_or_init(|| (gpu, len)))
}

const OUTSIDE_INLINE: usize = 4;

/// Stack-first storage for the disjoint pieces returned by [`outside`].
/// `cards_own` holds only frame heaps 4 and 5 (typically 2–4 ranges), so
/// announcements never heap-allocate under `FEED`.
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
/// card's own ranges as they are then. Each range's bytes are taken and
/// its copy queued in one section of the lock, so a later copy of the same
/// bytes holds later bytes.
///
/// With `LEONIDA_FED_STAGE_UNLOCKED` (fed by copies, without the check):
/// the section of the lock reserves each range's upload memory and queues
/// its copy, and the bytes are taken once the lock is let go, so the
/// title's threads do not wait for each other's copies. Each send to the
/// copy queue waits for the writes whose copies it took ([`drained`]).
/// Two announcements of the same bytes made at the same moment by two
/// threads are then queued in the order of the lock and read in either
/// order: the later copy may hold the earlier read
/// (counted with `LEONIDA_CARD_TIMES`, [`note`]).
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
    // Written in place with no lock (`LEONIDA_FED_INPLACE_UNLOCKED`): in
    // the count of writes in flight first, then the card's own ranges as
    // this thread's snapshot has them.
    if stop != 0
        && let Some(card) = UNLOCKED.get()
    {
        let guard = IN_FLIGHT.enter();
        let noted = crate::cardzones::times().then_some(NOTES);
        let light = LIGHT.load(Ordering::Relaxed).then_some(&LIGHT_COUNTS);
        let wide = WIDE.load(Ordering::Relaxed);
        with_cards_own_here(|own| write_unlocked(card, guard, noted, light, wide, own, start, address.max(start), end.min(stop), event));
        return;
    }
    let unlocked = STAGE_UNLOCKED.load(Ordering::Relaxed);
    let into = Into {
        lock: &FEED,
        flight: &IN_FLIGHT,
        unlocked,
        noted: (unlocked && crate::cardzones::times()).then_some(NOTES),
        staged: &STAGED,
    };
    if let Some((from, to)) =
        written_into(&into, |feed| feed.heap.as_ref().map(|heap| (heap.start, heap.end)), Want::make, address, len, event)
    {
        missed(from, to);
    }
}

/// Where an announcement goes: the process's feed and its count of writes
/// in flight, or a test's own.
struct Into {
    lock: &'static Mutex<Feed>,
    flight: &'static WritesInFlight,
    /// [`Mode::stage_unlocked`].
    unlocked: bool,
    /// Where writers outside the lock note their ranges ([`note`]); none:
    /// overlaps are not counted.
    noted: Option<Notes>,
    /// Where the writes made after the lock are timed ([`STAGED`]).
    staged: &'static [AtomicU64; 2],
}

#[cfg(test)]
thread_local! {
    /// What a test has a writer do between its section of the lock and
    /// its writes ([`written_into`]), on the writer's thread.
    static AFTER_LOCK: std::cell::Cell<Option<fn()>> = const { std::cell::Cell::new(None) };
}

/// [`written`] into `into`'s feed: `span` answers the heap's title range
/// once its card buffer is made, `make` makes upload memory wanted, with
/// no lock held. What did not go up, `[from, to)`: it made none.
fn written_into(
    into: &Into,
    span: impl Fn(&Feed) -> Option<(usize, usize)>,
    make: impl Fn(Want) -> Option<Made>,
    address: usize,
    len: usize,
    event: Event,
) -> Option<(usize, usize)> {
    let end = address.saturating_add(len);
    // Where the bytes not yet queued begin, and upload memory made for the
    // range there.
    let mut at = address;
    let mut made: Option<Made> = None;
    // Whether this announcement is counted among those refused in part.
    let mut refused = false;
    loop {
        let (mut feed, waited) = feed_waited(into.lock);
        if let Some(waited) = waited {
            lock_waited(event, waited);
        }
        let held = std::time::Instant::now();
        let Some((start, stop)) = span(&feed) else {
            drop(feed);
            drop(made);
            count(DROPPED, 1);
            count(DROPPED + 1, len as u64);
            return None;
        };
        let (from, to) = (at.max(start), end.min(stop));
        // The range that wants upload memory, and where it begins.
        let mut wanted: Option<(Want, usize)> = None;
        // Written after the lock ([`Mode::stage_unlocked`]; never with the
        // check, whose model has its one writer under the lock): what this
        // section reserved, and its place in the count of writes in
        // flight from its first reserve until they are written. (The
        // list is made at the first reserve: a section that writes under
        // the lock makes none.)
        let staged = into.unlocked && !feed.checking();
        let mut takes: Option<Takes> = None;
        let mut guard: Option<InFlightGuard> = None;
        if from < to {
            let pieces = outside(from, to, &feed.cards_own);
            let mut kept = 0;
            // The slot writes enter now, read under the lock, where a
            // drain flips it ([`drained`]).
            let slot = if staged { into.flight.slot() } else { 0 };
            for (a, b) in pieces {
                if staged {
                    match feed.reserve(start, a, b, &mut made) {
                        Ok(take) => {
                            if guard.is_none() {
                                guard = Some(into.flight.enter_at(slot));
                            }
                            takes.get_or_insert_with(Takes::new).push(take);
                            kept += b - a;
                            count(2 * event as usize, 1);
                            count(2 * event as usize + 1, (b - a) as u64);
                            crate::fedsame::announced(start, stop, a, b, event as usize);
                        }
                        Err(want) => {
                            wanted = Some((want, a));
                            break;
                        }
                    }
                    continue;
                }
                match feed.queue_timed(start, a, b, &mut made) {
                    Ok(()) => {
                        kept += b - a;
                        count(2 * event as usize, 1);
                        count(2 * event as usize + 1, (b - a) as u64);
                        crate::fedsame::announced(start, stop, a, b, event as usize);
                        // With the check: the differing runs this covers are stated.
                        #[cfg(feature = "diagnostics")]
                        if let Feed { follow, model: Some(model), .. } = &mut *feed {
                            follow.stated(a, b, event, model, start);
                        }
                    }
                    Err(want) => {
                        wanted = Some((want, a));
                        break;
                    }
                }
            }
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
        count(HELD_NS, section_ns(held.elapsed()));
        // What the section reserved is written now, by this thread alone
        // and with no lock: a drain that took its copies waits until this
        // writer has left the count.
        if let Some(takes) = &takes {
            let noted = into.noted.map(|notes| (notes, notes.begin(from, to)));
            #[cfg(test)]
            if let Some(stop) = AFTER_LOCK.get() {
                stop();
            }
            let timed = takes.run();
            if timed[0] > 0 {
                into.staged[0].fetch_add(timed[0], Ordering::Relaxed);
                into.staged[1].fetch_add(timed[1], Ordering::Relaxed);
            }
            if let Some((notes, shard)) = noted {
                notes.end(shard);
            }
        }
        // (Before upload memory is made: the host's call may wait.)
        drop(guard);
        // Made for a range that came out otherwise: dropped unlocked.
        drop(made.take());
        let (want, a) = wanted?;
        match make(want) {
            Some(m) => made = Some(m),
            None => return Some((a, to)),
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
    if end != 0 && at < end && at.saturating_add(len) > start {
        written(at, len, Event::Layer);
    }
}

/// The set of title address ranges `[from, to)` the card alone writes (the
/// title's frame heaps 4 and 5) is now `ranges`: what an announcement holds
/// there is refused ([`written`]). The hooks tell it at each frame flip.
pub fn cards_own(ranges: &[(usize, usize)]) {
    let mut own: Vec<(usize, usize)> = ranges.iter().copied().filter(|&(a, b)| a < b).collect();
    own.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(own.len());
    for (a, b) in own {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    cards_own_into(&FEED, &IN_FLIGHT, || UNLOCKED.get().is_some(), joined);
}

/// `LEONIDA_FED_SAME_CARDS`, asked by [`cards_own_into`] at each flip.
fn same_cards_pass() -> bool {
    #[cfg(test)]
    if let Some(on) = SAME_CARDS_PASS.get() {
        return on;
    }
    crate::perf_flags::fed_same_cards()
}

#[cfg(test)]
thread_local! {
    /// What a test has [`same_cards_pass`] say on its thread.
    static SAME_CARDS_PASS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// [`cards_own`] of `lock`'s feed, the ranges `joined` (sorted and
/// apart). `unlocked`, asked under the lock: whether announcements write
/// with no lock of the feed's ([`Mode::unlocked`]).
///
/// The flip tells them at every frame, and they are the same from one to the
/// next: the title places the buffers of its heaps once. Nothing is published
/// then and nobody waited for: what the wait below keeps apart is a write
/// planned with ranges that are not the card's any more, and there is none.
/// (What was published last is what the feed holds: [`fill`] publishes it
/// before the first writer without the lock, each change here after.) It
/// waited for every write of the heap in flight, whose ever, with the title's
/// render thread idle until the flip was over.
fn cards_own_into(lock: &'static Mutex<Feed>, flight: &'static WritesInFlight, unlocked: impl FnOnce() -> bool, joined: Vec<(usize, usize)>) {
    let unlocked = {
        let mut feed = Held(lock.lock().unwrap_or_else(|e| e.into_inner()));
        if feed.cards_own == joined && same_cards_pass() {
            return;
        }
        // Asked under the lock, where the first fill decides it: a change
        // that waited for that fill's lock sees what it decided.
        let unlocked = unlocked();
        if unlocked {
            cards_published(&joined);
        }
        feed.cards_own = joined;
        unlocked
    };
    // Under the lock an announcement was either before this change or
    // after it. With no lock a write planned with the ranges as they were
    // could still be running when the hooks go on with the flip, and put
    // title bytes over a range the card now owns: no such write is in
    // flight when this returns. (A writer that enters after this flip
    // reads the ranges after its entry, so the new ones.)
    if unlocked {
        flight.settle(true);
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
/// calls): what did not go up is announced again ([`announce_missed`]).
/// With the check, title memory is compared with what went up, the
/// flip is counted ([`FLIPS`]), and the differing ranges of lists' reads
/// that are followed far enough are settled ([`Follow::flipped`]).
pub fn flipped() {
    announce_missed(&MISSED, &ANY_MISSED, |from, to| written(from, to - from, Event::Flip));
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

/// With the check, since the last report: announced ranges that changed
/// bytes in pages a list in flight reads, those bytes, and reads not noted.
#[cfg(feature = "diagnostics")]
static REWRITTEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// With the check: the 4 KiB pages of the heap that lists of submissions
/// not yet finished on the card were sent to read.
#[cfg(any(feature = "diagnostics", test))]
struct InFlight {
    /// Per page of the heap: noted reads covering it whose submission has
    /// not finished.
    pages: Vec<u16>,
    /// The noted reads in the order of their submissions: the submission's
    /// number and its pages `[from, to)`.
    noted: std::collections::VecDeque<(u64, u32, u32)>,
    /// Reads not noted: [`InFlight::MOST`] were kept already.
    full: u64,
}

#[cfg(any(feature = "diagnostics", test))]
impl InFlight {
    /// Noted reads kept at most: a page's count then never passes what it
    /// can hold.
    const MOST: usize = u16::MAX as usize;

    const fn new() -> InFlight {
        InFlight { pages: Vec::new(), noted: std::collections::VecDeque::new(), full: 0 }
    }

    /// A list of submission `number` reads offsets `[from, to)` of a heap
    /// of `heap` bytes.
    fn sent(&mut self, heap: usize, number: u64, from: usize, to: usize) {
        let to = to.min(heap);
        if from >= to {
            return;
        }
        if self.noted.len() >= Self::MOST {
            self.full += 1;
            return;
        }
        if self.pages.len() < heap.div_ceil(4096) {
            self.pages.resize(heap.div_ceil(4096), 0);
        }
        let (first, end) = (from >> 12, ((to - 1) >> 12) + 1);
        for page in &mut self.pages[first..end] {
            *page = page.saturating_add(1);
        }
        self.noted.push_back((number, first as u32, end as u32));
    }

    /// Every submission up to `finished` has finished on the card.
    ///
    /// (Submissions' numbers rise in the order their lists are checked,
    /// under the submission lock, so the notes are in order and the walk
    /// stops at the first number still in flight.)
    fn landed(&mut self, finished: u64) {
        while let Some(&(number, first, end)) = self.noted.front() {
            if number > finished {
                break;
            }
            for page in &mut self.pages[first as usize..end as usize] {
                *page = page.saturating_sub(1);
            }
            self.noted.pop_front();
        }
    }

    /// Of the bytes at offset `at` that differ between `old` and `new`,
    /// those in pages a list in flight reads.
    fn rewritten(&self, at: usize, old: &[u8], new: &[u8]) -> u64 {
        if self.noted.is_empty() {
            return 0;
        }
        let read = |offset: usize| self.pages.get(offset >> 12).is_some_and(|&n| n > 0);
        old.iter().zip(new).enumerate().filter(|&(i, (a, b))| a != b && read(at + i)).count() as u64
    }
}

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
    pub(super) const WIDEST: u64 = super::WIDEST_READ;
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
/// in the model, and its copy goes ahead of the submission; written in
/// place, this lock is what puts a whole announcement before or after the
/// comparison, which a run without the check does not have). A range that
/// differs is counted by its reader ([`ReaderKey`]), followed ([`Follow`]),
/// and the first [`reads::SAID_MOST`] apart ones of each part since the
/// last report are said with
/// the list's submission, the runs of differing bytes, and sixteen bytes of
/// both from the first that differs.
#[cfg(feature = "diagnostics")]
fn compare(ranges: &[(u64, u64, Asker)], sent: Sent) {
    let mut feed = feed();
    let Some(heap) = feed.heap.as_ref().map(|heap| (heap.start, heap.end)) else { return };
    compare_in(&mut feed, heap, ranges, sent);
}

/// [`compare`] in `feed`, whose heap is title memory `[heap.0, heap.1)`:
/// apart from the feed's lock and its card buffer, so that a test can hand
/// it a feed of its own.
#[cfg(feature = "diagnostics")]
fn compare_in(feed: &mut Feed, heap: (usize, usize), ranges: &[(u64, u64, Asker)], sent: Sent) {
    let add = |at: usize, n: u64| {
        READS[at].fetch_add(n, Ordering::Relaxed);
    };
    let heap = heap.0..heap.1;
    let Feed { model, follow, cards_own, regions, inflight, .. } = feed;
    let Some(model) = model.as_ref() else { return };
    let transient = (TRANSIENT[0].load(Ordering::Relaxed) as usize, TRANSIENT[1].load(Ordering::Relaxed) as usize);
    let late = FLIPS.load(Ordering::Relaxed).saturating_sub(sent.recorded);
    let mut now: Vec<u8> = Vec::new();
    for &(address, len, asker) in ranges {
        let (from, to) = ((address as usize).max(heap.start), (address.saturating_add(len) as usize).min(heap.end));
        if from >= to {
            continue;
        }
        inflight.sent(heap.end - heap.start, sent.number, from - heap.start, to - heap.start);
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

/// The bytes of the widest ask the check compares ([`reads::WIDEST`]).
#[cfg(any(feature = "diagnostics", test))]
const WIDEST_READ: u64 = 1 << 20;

/// The census's line ([`REWRITTEN`], taken), per frame over `frames`.
#[cfg(feature = "diagnostics")]
fn rewritten_line(frames: f64) -> String {
    let [ranges, bytes, full] = REWRITTEN.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    rewritten_words(ranges, bytes, full)
}

/// The census's line for `ranges` announced ranges that changed `bytes`
/// bytes under lists in flight and `full` reads not noted. It bounds, per
/// page, the reads the check notes ([`Reads::note`]) and no others: what
/// that leaves out is named, since a 0 here says nothing of those reads.
#[cfg(any(feature = "diagnostics", test))]
fn rewritten_words(ranges: f64, bytes: f64, full: f64) -> String {
    format!(
        "the fed graphics heap's check, bytes changed under lists in flight, per frame:\n  \
         {ranges:.2} announced ranges changed {bytes:.0} bytes in 4 KiB pages that lists not yet finished on the card were sent to read\n  \
         an upper bound per page over the reads the check notes (a page counts whole), not over all reads; {full:.2} reads not noted, the note full\n  \
         not seen at all: reads through unordered-access views, of a copy's destination, of the view heap's views picked by index,\n  \
         of whole copies read for ray tracing, asks of no declared size and asks wider than {} bytes\n  \
         the reads line counts those as \"not compared\": read this figure beside them, a 0 here clears only the reads noted\n  \
         written in place these bytes reach the card at the announcement; fed by copies, at the next submission's copy",
        WIDEST_READ,
    )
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
    tracing::debug!("{}", rewritten_line(frames));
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

/// For the frame line: the counts go to `crate::copyshare`'s line once a
/// minute ([`fed_counts`], at every frame line, fed or not); then, when the
/// heap is fed: per frame, the ranges taken (their copies queued, or
/// written in place) and their megabytes by
/// [`Event`], the ranges refused and dropped, and the microseconds
/// announcements held the feed's lock. (What the copy queue was sent, and
/// the submissions put behind it: `crate::host` `copy_line`.)
pub(crate) fn line(frames: f64) {
    let c: [u64; 2 * EVENTS + 6] = std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));
    let wrote = WROTE.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let (c, wrote) = if LIGHT.load(Ordering::Relaxed) { with_light(&LIGHT_COUNTS, c, wrote) } else { (c, wrote) };
    let waited = WAITED.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let enqueue = ENQUEUE.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let met = MET.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let staged = STAGED.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let overlap = OVERLAP.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let batches = BATCHES.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let fed = fed_minute(fed_counts(&c), wrote, met, waited, enqueue, staged, overlap, batches);
    crate::copyshare::fed_second(fed);
    if !made() {
        return;
    }
    let gathered = gathered_line(frames);
    if !gathered.is_empty() {
        if crate::phasestats::on() {
            tracing::info!("{gathered}");
        } else {
            tracing::debug!("{gathered}");
        }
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
    let said = || format!(
        "the fed graphics heap per frame: ranges taken (MB), copied or written in place, at cache write-backs {:.1} ({:.2}), the frame heaps' flip \
         {:.1} ({:.2}), transient releases {:.1} ({:.2}), transient kicks {:.1} ({:.2}), retired transient pages still held at an \
         enqueue {:.1} ({:.2}), the material constants {:.1} \
         ({:.2}), the record pool {:.1} ({:.2}), views' instance lists {:.1} ({:.2}), writes of ours {:.1} ({:.2}); ranges refused in the card's own \
         memory {:.2} ({:.3} MB), dropped before \
         the card buffer was made {:.2} ({:.3} MB); the feed's lock held by announcements {:.1} microseconds; reads of \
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
    // (Which announcement carries the bytes, beside `crate::betweenruns`' line.)
    if crate::phasestats::on() {
        tracing::info!("{}", said());
    } else {
        tracing::debug!("{}", said());
    }
    lie_line(frames);
    crate::fedsame::line(frames, &EVENT_NAMES);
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

/// Counts how the copies of one send lie in the card buffer ([`LIE`]), for
/// what fewer and larger copies could be: copies that touch are one copy
/// if their upload pieces touch as well; copies with a gap between are one
/// only by a copy that writes the gap too.
fn lie(queued: &[Queued]) {
    let mut order: Vec<&Queued> = queued.iter().collect();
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
                    counts[4] += u64::from(q.buffer == r.buffer && q.offset == r.offset + r.len);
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

/// Invokes `on_taken(arena)` once per original staging cut represented by
/// `queued` (accounting for coalesced [`Queued::pieces`]).
fn take_queued_pieces<T>(
    queued: &[T],
    mut arena_and_pieces: impl FnMut(&T) -> (Option<usize>, u32),
    mut on_taken: impl FnMut(Option<usize>),
) {
    for q in queued {
        let (arena, pieces) = arena_and_pieces(q);
        for _ in 0..pieces {
            on_taken(arena);
        }
    }
}

/// The card buffer the feed's copies go to, for [`drained`].
fn card_buffer_of(feed: &Feed) -> Option<ID3D12Resource> {
    feed.heap.as_ref().map(|heap| heap.shadow.buffer.clone())
}

/// The copies queued so far, taken for submission `number` in one section
/// of `lock`, with what `with` answers of the feed there (`None` of it:
/// nothing is answered); `None` with nothing queued.
///
/// `unlocked` ([`Mode::stage_unlocked`]): the upload memory of a copy
/// queued may not be written yet. The count of writes in flight is flipped
/// in the lock section, where writers enter it, and once the lock is let go
/// the drain waits until the slot it left is empty: every writer whose
/// copy is in the queue taken entered that slot under the lock. A drain
/// that finds nothing queued flips nothing: a writer with no copy in a
/// queue taken is not waited for, its copy is in the next one. Adapted
/// from a GPL-3.0-or-later port (see docs/credits.md).
fn drained<T>(
    lock: &'static Mutex<Feed>,
    flight: &'static WritesInFlight,
    unlocked: bool,
    number: u64,
    with: impl FnOnce(&Feed) -> Option<T>,
) -> Option<(Vec<Queued>, T)> {
    let mut feed = Held(lock.lock().unwrap_or_else(|e| e.into_inner()));
    // The ranges gathered (`LEONIDA_FED_GATHER`) go in the queue taken;
    // what wants upload memory not yet made waits for the next send.
    let unsent = feed.flush_gathered(&mut None).is_err();
    QUEUED.store(unsent, Ordering::Release);
    if feed.queued.is_empty() {
        return None;
    }
    let old = unlocked.then(|| flight.flip());
    let queued = std::mem::take(&mut feed.queued);
    crate::fedsame::taken();
    take_queued_pieces(&queued, |q| (q.arena, q.pieces), |arena| feed.staging.taken(arena, number));
    let with = with(&feed);
    drop(feed);
    if let Some(old) = old {
        let (found, ns) = flight.wait(old);
        MET[0].fetch_add(1, Ordering::Relaxed);
        if found {
            MET[1].fetch_add(1, Ordering::Relaxed);
            MET[2].fetch_add(ns, Ordering::Relaxed);
        }
    }
    Some((queued, with?))
}

/// Drains queued fed-heap copies for submission `number` so `Host::submit`
/// can batch them with disjoint `small_send` copies in one `copy_send` call.
pub(crate) fn take_for_send(number: u64) -> Option<(Vec<Queued>, ID3D12Resource)> {
    if GATHERING.load(Ordering::Relaxed) {
        gathered_out(&FEED, Want::make);
    }
    let unlocked = STAGE_UNLOCKED.load(Ordering::Relaxed);
    let (queued, buffer) = drained(&FEED, &IN_FLIGHT, unlocked, number, card_buffer_of)?;
    if crate::cardzones::times() {
        lie(&queued);
        crate::fedsame::sent(queued.iter().map(|q| q.len).sum());
    }
    crate::fedback::before_send(&buffer);
    Some((queued, buffer))
}

/// Ahead of host submission `number`'s lists: every copy queued so far goes
/// to the copy queue (`Host::copy_send`), in the order queued, the staging
/// pieces taken by `number`. The submission's queue goes behind them where
/// its lists are sent (`Host::behind_copies`).
pub(crate) fn send(host: &crate::host::Host, number: u64) {
    if GATHERING.load(Ordering::Relaxed) {
        gathered_out(&FEED, Want::make);
    }
    let unlocked = STAGE_UNLOCKED.load(Ordering::Relaxed);
    let Some((queued, buffer)) = drained(&FEED, &IN_FLIGHT, unlocked, number, card_buffer_of) else { return };
    if crate::cardzones::times() {
        lie(&queued);
        crate::fedsame::sent(queued.iter().map(|q| q.len).sum());
    }
    crate::fedback::before_send(&buffer);
    // Borrow both destination (`&buffer`) and source (`&q.buffer`) via `CopyRef`
    // so `copy_send_refs` performs zero per-copy COM AddRef/Release traffic.
    let copies: Vec<CopyRef<'_>> = queued
        .iter()
        .map(|q| CopyRef {
            class: CopyClass::Heap,
            to: &buffer,
            from: &q.buffer,
            offset: q.offset,
            at: q.at,
            len: q.len,
        })
        .collect();
    host.copy_send_refs(number, &copies);
    // A buffer of its own is kept until this submission has finished (its
    // queue ran behind the copy); an arena's piece by its arena.
    for q in queued {
        if q.arena.is_none() {
            crate::host::retire(q.buffer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_section_under_a_microsecond_counts_its_nanoseconds() {
        assert_eq!(section_ns(std::time::Duration::from_nanos(600)), 600);
        assert_eq!(section_ns(std::time::Duration::from_micros(3)), 3_000);
    }

    #[test]
    fn the_minute_line_gets_the_ranges_their_bytes_and_the_lock_time() {
        let mut c = [0u64; 2 * EVENTS + 6];
        for event in 0..EVENTS {
            c[2 * event] = 10 + event as u64;
            c[2 * event + 1] = 1_000 * (1 + event as u64);
        }
        // What is not a range taken: refused, dropped, faulted reads.
        c[REFUSED] = 70_000;
        c[REFUSED + 1] = 80_000;
        c[DROPPED] = 90_000;
        c[DROPPED + 1] = 100_000;
        c[FAULTED] = 110_000;
        c[HELD_NS] = 123_456;
        let events = EVENTS as u64;
        let ranges = 10 * events + events * (events - 1) / 2;
        let bytes = 1_000 * events * (events + 1) / 2;
        assert_eq!(fed_counts(&c), [ranges, bytes, 123_456]);
    }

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
    fn coalesce_span_merges_only_contiguous_arena_copies_and_tracks_pieces() {
        // Touching arena cuts merge cleanly.
        assert_eq!(can_coalesce_span(Some(0), 0, 1024, 256, 1, Some(0), 256, 1280, 512), Some(768));
        // Non-16-aligned previous length -> next staging cut padded, offset does not touch -> no merge.
        assert_eq!(can_coalesce_span(Some(0), 0, 1024, 20, 1, Some(0), 32, 1044, 16), None);
        // Destination gap -> no merge (never overwrites gap bytes).
        assert_eq!(can_coalesce_span(Some(0), 0, 1024, 256, 1, Some(0), 256, 1280 + 64, 256), None);
        // Overlapping / out-of-order destination -> no merge.
        assert_eq!(can_coalesce_span(Some(0), 0, 1024, 256, 1, Some(0), 256, 1024, 256), None);
        // Different staging arena -> no merge.
        assert_eq!(can_coalesce_span(Some(0), 0, 1024, 256, 1, Some(1), 256, 1280, 256), None);
        // Standalone upload buffer (`arena: None`) -> never merged (each must retire separately).
        assert_eq!(can_coalesce_span(None, 0, 1024, 256, 1, None, 256, 1280, 256), None);
        // Piece count saturation guard.
        assert_eq!(can_coalesce_span(Some(0), 0, 1024, 256, u32::MAX, Some(0), 256, 1280, 256), None);

        // Simulate a stream of cuts and verify total `pieces` equals total cuts (preserving Staging::waiting).
        struct FakeQueued {
            arena: Option<usize>,
            offset: u64,
            at: u64,
            len: u64,
            pieces: u32,
        }
        let mut q: Vec<FakeQueued> = Vec::new();
        let mut staging_offset = 0u64;
        let mut total_cuts = 0u32;
        for i in 0..200u64 {
            let len: u64 = if i % 11 == 0 { 20 } else { 256 };
            let at = if i % 25 == 0 { i * 1024 } else { q.last().map_or(0, |p| p.at + p.len) };
            let offset = staging_offset;
            staging_offset += len.next_multiple_of(16);
            total_cuts += 1;
            if let Some(prev) = q.last_mut()
                && let Some(merged_len) =
                    can_coalesce_span(prev.arena, prev.offset, prev.at, prev.len, prev.pieces, Some(0), offset, at, len)
            {
                prev.len = merged_len;
                prev.pieces += 1;
            } else {
                q.push(FakeQueued { arena: Some(0), offset, at, len, pieces: 1 });
            }
        }
        assert!(q.len() < 40, "expected substantial coalescing, got {} entries from 200 cuts", q.len());
        assert_eq!(q.iter().map(|e| e.pieces).sum::<u32>(), total_cuts);
    }

    #[test]
    fn staging_taken_decremented_once_per_coalesced_cut() {
        // Mirrors `Staging::cut_current` (+1 waiting per cut) and `Staging::taken`
        // (-1 waiting per call) across 2 arenas plus standalone (`arena: None`) cuts,
        // exercising the exact `take_queued_pieces` drain helper used by `take_for_send` and `send`.
        struct Entry {
            arena: Option<usize>,
            offset: u64,
            at: u64,
            len: u64,
            pieces: u32,
        }

        let mut waiting = [0u32; 2];
        let mut cuts_per_arena = [0u32; 2];
        let mut standalone_cuts = 0u32;
        let mut arena_off = [0u64; 2];
        let mut queued: Vec<Entry> = Vec::new();

        let mut push_cut = |arena: Option<usize>, at: u64, len: u64| {
            let offset = match arena {
                Some(i) => {
                    waiting[i] += 1;
                    cuts_per_arena[i] += 1;
                    let off = arena_off[i];
                    arena_off[i] += len.max(1).next_multiple_of(16);
                    off
                }
                None => {
                    standalone_cuts += 1;
                    0
                }
            };
            if let Some(prev) = queued.last_mut()
                && let Some(merged_len) =
                    can_coalesce_span(prev.arena, prev.offset, prev.at, prev.len, prev.pieces, arena, offset, at, len)
            {
                prev.len = merged_len;
                prev.pieces += 1;
            } else {
                queued.push(Entry { arena, offset, at, len, pieces: 1 });
            }
        };

        // 5 contiguous cuts in arena 0 -> coalesced into 1 entry with pieces == 5.
        for i in 0..5u64 {
            push_cut(Some(0), 0x1000 + i * 256, 256);
        }
        // Standalone cut (`arena: None`) -> never merges.
        push_cut(None, 0x1500, 256);
        // 4 contiguous cuts in arena 1 -> coalesced into 1 entry with pieces == 4.
        for i in 0..4u64 {
            push_cut(Some(1), 0x4000 + i * 512, 512);
        }
        // Non-16-aligned tail merges into the preceding aligned run, while the cut
        // AFTER it (offset padded to 16 bytes) does NOT merge across the 12-byte pad.
        push_cut(Some(1), 0x4800, 20);
        push_cut(Some(1), 0x4814, 64);

        assert_eq!(queued.len(), 4);
        assert_eq!(queued[0].pieces, 5);
        assert_eq!(queued[1].pieces, 1);
        assert_eq!(queued[2].pieces, 5);
        assert_eq!(queued[3].pieces, 1);
        assert_eq!(waiting, [5, 6]);

        let mut taken_per_arena = [0u32; 2];
        let mut taken_none = 0u32;
        take_queued_pieces(
            &queued,
            |e| (e.arena, e.pieces),
            |arena| match arena {
                Some(i) => {
                    assert!(waiting[i] > 0, "Staging::taken underflow on arena {i}");
                    waiting[i] -= 1;
                    taken_per_arena[i] += 1;
                }
                None => taken_none += 1,
            },
        );
        assert_eq!(waiting, [0, 0]);
        assert_eq!(taken_per_arena, cuts_per_arena);
        assert_eq!(taken_none, standalone_cuts);
    }

    #[test]
    fn queued_mirror_concurrent_append_and_drain_never_hides_nonempty_queue() {
        use std::sync::atomic::AtomicUsize;

        // Mirrors the exact `FEED` + `QUEUED` protocol:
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

    /// With the card buffer mapped, an announced range's bytes are in the
    /// mapping when `queue` returns, nothing is queued for the copy queue
    /// and no upload memory is asked for; the store fence runs once, when
    /// the lock is let go, and not for a lock section that wrote nothing.
    #[test]
    fn a_range_written_in_place_queues_nothing_and_is_fenced_when_the_lock_is_let_go() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let _counted = counted();
        let title: Vec<u8> = (0..8192u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut card_memory = vec![0xAAu8; 8192];
        // SAFETY: the test's own bytes, written under `LOCK` only.
        let card = unsafe { crate::cardwrite::CardBytes::new(card_memory.as_mut_ptr(), card_memory.len()) }.expect("a mapping");
        let start = title.as_ptr() as usize;
        let fences = || crate::cardwrite::FENCES.get();
        let before = fences();
        {
            let mut feed = Held(LOCK.lock().unwrap());
            feed.inplace = Some(card);
            let mut made: Option<Made> = None;
            assert!(feed.queue(start, start + 100, start + 4196, &mut made).is_ok());
            assert!(feed.queue(start, start + 6000, start + 6016, &mut made).is_ok());
            assert!(feed.queued.is_empty(), "nothing goes to the copy queue");
            assert!(made.is_none(), "no upload memory is asked for");
            assert_eq!(fences(), before, "one fence for the lock section, when it ends");
        }
        assert_eq!(fences(), before + 1);
        assert_eq!(&card_memory[100..4196], &title[100..4196]);
        assert_eq!(&card_memory[6000..6016], &title[6000..6016]);
        assert!(card_memory[..100].iter().chain(&card_memory[4196..6000]).chain(&card_memory[6016..]).all(|&b| b == 0xAA));
        drop(Held(LOCK.lock().unwrap()));
        assert_eq!(fences(), before + 1, "a lock section that wrote nothing is not fenced");
    }

    /// The fed copy's mapping is given to the first fill and to nobody
    /// else: `Shadow::inplace` asks for a `FirstFill`, which only this
    /// file can make (its field is private) and makes once, in `fill`.
    /// Whoever else holds the fed copy (`holding`, `copy_holding`) cannot
    /// get a second writer out of it.
    #[test]
    fn the_fed_copys_mapping_goes_to_the_first_fill_alone() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        assert!(code.len() < source.len(), "the tests were not found");
        assert!(code.contains("\npub(crate) struct FirstFill(());\n"), "a private field: made in this file only");
        assert_eq!(code.matches("FirstFill(())").count(), 2, "the type and one place that makes it");
        let from = code.find("\npub(crate) fn fill(").expect("fill");
        let fill = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        assert_eq!(fill.matches("feed.inplace = shadow.inplace(&FirstFill(())).cloned();").count(), 1, "{fill}");
        let shadow = include_str!("shadow.rs").replace("\r\n", "\n");
        assert!(
            shadow.contains(
                "    pub(crate) fn inplace(&self, _: &crate::heapfeed::FirstFill) -> Option<&crate::cardwrite::CardBytes> {\n"
            ),
            "the accessor asks for the first fill's token and lends the mapping"
        );
    }

    #[test]
    fn the_start_line_says_how_the_heap_is_fed() {
        assert!(fed_words(false).contains("through the copy queue"));
        let in_place = fed_words(true);
        assert!(in_place.contains("written in place") && in_place.contains("LEONIDA_FED_INPLACE"), "{in_place}");
        assert!(!in_place.contains("through the copy queue"), "{in_place}");
    }

    #[test]
    fn bytes_changed_under_a_list_in_flight_are_counted_until_its_submission_finishes() {
        let mut flying = InFlight::new();
        let heap = 64 << 10;
        // Submission 7 reads the second page and a little of the third.
        flying.sent(heap, 7, 4096, 8200);
        let old = vec![1u8; 12288];
        let mut new = old.clone();
        new[100] = 2; // first page: nobody in flight reads it
        new[5000] = 2; // second page
        new[5001] = 2;
        new[9000] = 2; // third page: read in part, counted whole
        assert_eq!(flying.rewritten(0, &old, &new), 3);
        assert_eq!(flying.rewritten(0, &old, &old), 0, "the same bytes again are no rewrite");
        // An announcement that starts inside a page.
        assert_eq!(flying.rewritten(4990, &old[4990..5010], &new[4990..5010]), 2);
        flying.landed(6);
        assert_eq!(flying.rewritten(0, &old, &new), 3, "submission 7 has not finished");
        flying.landed(7);
        assert_eq!(flying.rewritten(0, &old, &new), 0);
    }

    #[test]
    fn reads_of_two_submissions_on_one_page_land_one_by_one_and_a_full_note_is_counted() {
        let mut flying = InFlight::new();
        let heap = 16 << 10;
        flying.sent(heap, 3, 0, 10);
        flying.sent(heap, 4, 20, 30);
        let (old, new) = ([0u8; 64], [1u8; 64]);
        flying.landed(3);
        assert_eq!(flying.rewritten(0, &old, &new), 64, "submission 4 still reads the page");
        flying.landed(4);
        assert_eq!(flying.rewritten(0, &old, &new), 0);
        // Past the heap's end and empty ranges are left out.
        flying.sent(heap, 5, heap, heap + 10);
        flying.sent(heap, 5, 8, 8);
        assert_eq!(flying.noted.len(), 0);
        for _ in 0..InFlight::MOST + 2 {
            flying.sent(heap, 9, 0, 1);
        }
        assert_eq!(flying.full, 2);
        flying.landed(9);
        assert!(flying.pages.iter().all(|&n| n == 0), "every page's count came back to 0");
    }

    /// Until `what` holds, for 10 s at most (a stand-in for a wait that
    /// never ends: the assertion after it then says what did not happen).
    fn until(what: impl Fn() -> bool) -> bool {
        let began = std::time::Instant::now();
        while !what() {
            if began.elapsed() > std::time::Duration::from_secs(10) {
                return false;
            }
            std::thread::yield_now();
        }
        true
    }

    #[test]
    fn a_write_that_entered_before_the_flip_is_waited_for() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static SETTLED: AtomicBool = AtomicBool::new(false);
        let writer = FLIGHT.enter();
        let submission = std::thread::spawn(|| {
            let found = FLIGHT.settle(true);
            SETTLED.store(true, Ordering::SeqCst);
            found
        });
        // Blocked on the condition variable, or (the fault) gone through.
        until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || SETTLED.load(Ordering::SeqCst));
        assert!(!SETTLED.load(Ordering::SeqCst), "the submission went on with a write of before its flip in flight");
        assert_eq!(FLIGHT.waiters.load(Ordering::SeqCst), 1);
        drop(writer);
        let (found, ns) = submission.join().expect("the submission");
        assert!(SETTLED.load(Ordering::SeqCst));
        assert!(found && ns > 0, "found {found}, waited {ns} ns");
        assert_eq!(FLIGHT.waiters.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_write_that_entered_after_the_flip_is_not_waited_for() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static DONE: AtomicBool = AtomicBool::new(false);
        let old = FLIGHT.epoch.load(Ordering::SeqCst) & 1;
        assert_eq!(FLIGHT.settle(true), (false, 0), "nothing in flight: nothing found, no clock read");
        let writer = FLIGHT.enter();
        assert!(FLIGHT.any(old ^ 1), "the write is in the slot the flip opened");
        assert!(!FLIGHT.any(old));
        let waiting = std::thread::spawn(move || {
            let found = FLIGHT.wait(old);
            DONE.store(true, Ordering::SeqCst);
            found
        });
        assert!(until(|| DONE.load(Ordering::SeqCst)), "the wait for the old slot went behind a write of the new one");
        drop(writer);
        assert_eq!(waiting.join().expect("the wait"), (false, 0), "nothing found there, no clock read");
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    #[test]
    fn no_write_stamped_before_a_flip_is_still_inside_after_its_wait() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static CLOCK: AtomicU64 = AtomicU64::new(1);
        static INSIDE: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
        static STOP: AtomicBool = AtomicBool::new(false);
        let writers: Vec<_> = (0..8)
            .map(|i| {
                std::thread::spawn(move || {
                    let mut writes = 0u64;
                    while !STOP.load(Ordering::Relaxed) {
                        let guard = FLIGHT.enter();
                        // (After the guard's second look at the epoch.)
                        let stamp = CLOCK.fetch_add(1, Ordering::SeqCst);
                        INSIDE[i].store(stamp, Ordering::SeqCst);
                        for _ in 0..(writes % 7) * 20 {
                            std::hint::spin_loop();
                        }
                        INSIDE[i].store(0, Ordering::SeqCst);
                        drop(guard);
                        writes += 1;
                    }
                    writes
                })
            })
            .collect();
        // Under a loaded test run the writers may be scheduled late: the
        // flips begin once one has written, and go on past 20,000 until one
        // found a write in flight (10 s at most), so that the test meets
        // writes whatever the load.
        assert!(until(|| CLOCK.load(Ordering::SeqCst) > 1), "no writer wrote within 10 s");
        let began = std::time::Instant::now();
        let mut found = 0u64;
        let mut flip = 0u32;
        while flip < 20_000 || (found == 0 && began.elapsed() < std::time::Duration::from_secs(10)) {
            flip += 1;
            let t = CLOCK.fetch_add(1, Ordering::SeqCst);
            found += u64::from(FLIGHT.settle(true).0);
            for (i, inside) in INSIDE.iter().enumerate() {
                let stamp = inside.load(Ordering::SeqCst);
                if stamp != 0 && stamp <= t {
                    STOP.store(true, Ordering::Relaxed);
                    panic!("flip {flip}: writer {i}'s write stamped {stamp}, before the flip's {t}, is still inside after the wait");
                }
            }
        }
        STOP.store(true, Ordering::Relaxed);
        let writes: u64 = writers.into_iter().map(|w| w.join().expect("a writer")).sum();
        assert!(writes > 0 && found > 0, "{writes} writes, {found} flips found one in flight: the test met no write");
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    #[test]
    fn with_wait_off_a_write_in_flight_is_counted_and_not_waited_for() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        assert_eq!(FLIGHT.settle(false), (false, 0));
        let writer = FLIGHT.enter();
        assert_eq!(FLIGHT.settle(false), (true, 0), "found, and the call came back with the write in flight");
        // Not waited for, the write is in the slot of two flips ago: still found.
        assert_eq!(FLIGHT.settle(false), (true, 0), "a write that outlives two flips is in flight all the same");
        assert_eq!(FLIGHT.waiters.load(Ordering::SeqCst), 0);
        drop(writer);
        assert_eq!(FLIGHT.settle(false), (false, 0));
    }

    #[test]
    fn each_thread_counts_on_a_line_of_its_own() {
        assert_eq!(std::mem::align_of::<InFlightShard>(), 128);
        assert_eq!(WritesInFlight::new().shards.len(), 16);
        let here = my_inflight_shard();
        assert_eq!(my_inflight_shard(), here, "a thread keeps its line");
        // (Lines are dealt in turn; other tests' threads take theirs in
        // between, so one of four threads having this thread's line by
        // chance is allowed for, four of four is not.)
        let there: Vec<usize> = (0..4).map(|_| std::thread::spawn(my_inflight_shard).join().expect("a thread")).collect();
        assert!(here < 16 && there.iter().all(|&t| t < 16));
        assert!(there.iter().any(|&t| t != here), "two threads, two lines: {here} and {there:?}");
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let guard = FLIGHT.enter();
        assert_eq!(FLIGHT.shards[here].0[guard.slot].load(Ordering::SeqCst), 1, "the count is on this thread's line");
    }

    #[test]
    fn the_wait_blocks_and_never_yields() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let from = code.find("\n    fn wait(&self, slot: usize) -> (bool, u64) {\n").expect("the wait");
        let wait = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        assert!(wait.contains("std::hint::spin_loop();") && wait.contains("self.wait_cv.wait("), "{wait}");
        assert!(!wait.contains("yield_now") && !wait.contains("SwitchToThread") && !wait.contains("sleep"), "{wait}");
    }

    /// The copy path's entry: the slot is read under the feed's lock, where
    /// the drain flips too, so a write entered at a slot read before the
    /// flip is in the slot the drain waits out.
    #[test]
    fn a_write_entered_at_a_slot_read_before_the_flip_is_waited_for() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static WAITED: AtomicBool = AtomicBool::new(false);
        let writer = FLIGHT.enter_at(FLIGHT.slot());
        let old = FLIGHT.flip();
        assert_eq!(old, writer.slot, "the flip answers the slot it left");
        assert_eq!(FLIGHT.slot(), old ^ 1, "and later writes enter the other");
        let drain = std::thread::spawn(move || {
            let found = FLIGHT.wait(old);
            WAITED.store(true, Ordering::SeqCst);
            found
        });
        until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || WAITED.load(Ordering::SeqCst));
        assert!(!WAITED.load(Ordering::SeqCst), "the drain went on with a write of its slot in flight");
        assert_eq!(FLIGHT.waiters.load(Ordering::SeqCst), 1);
        drop(writer);
        let (found, ns) = drain.join().expect("the drain");
        assert!(found && ns > 0, "found {found}, waited {ns} ns");
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    /// The locked entry reads the epoch nowhere: its caller read the slot
    /// under the lock the flip is made under. (The lock-free entry looks a
    /// second time; this one must not be used without the lock.)
    #[test]
    fn the_locked_entry_makes_no_second_read_of_the_epoch() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let from = code.find("\n    fn enter_at(&'static self, slot: usize) -> InFlightGuard {\n").expect("the locked entry");
        let body = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        assert_eq!(body.matches("fetch_add").count(), 1, "{body}");
        assert!(!body.contains("epoch.load") && !body.contains("self.slot()"), "{body}");
        let from = code.find("\n    fn enter(&'static self) -> InFlightGuard {\n").expect("the lock-free entry");
        let body = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        assert_eq!(body.matches("self.epoch.load(").count(), 2, "the lock-free entry looks again after its add: {body}");
    }

    /// An announcement that finds the feed's lock free takes it and is not
    /// timed; one that finds it held is timed from before it blocks until
    /// it has the lock. The waits are counted, those of the layer's own
    /// writes among them and apart.
    #[test]
    fn an_announcement_that_found_the_lock_free_reads_no_clock_and_one_that_waited_is_timed() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let (held, waited) = feed_waited(&LOCK);
        assert_eq!(waited, None, "the lock was free");
        let caller = std::thread::spawn(|| feed_waited(&LOCK).1);
        let lock = &LOCK as *const Mutex<Feed> as usize;
        let blocked = || BLOCKED_ON.lock().unwrap_or_else(|e| e.into_inner()).contains(&lock);
        assert!(until(blocked), "the caller did not go to block on the lock held");
        std::thread::sleep(std::time::Duration::from_millis(2));
        drop(held);
        let waited = caller.join().expect("the caller").expect("a wait for a lock held is timed");
        assert!(waited > std::time::Duration::ZERO);
        let (_, again) = feed_waited(&LOCK);
        assert_eq!(again, None, "free again");

        let _counted = counted();
        let before = WAITED.each_ref().map(|c| c.load(Ordering::Relaxed));
        lock_waited(Event::WriteBack, std::time::Duration::from_nanos(300));
        lock_waited(Event::Layer, std::time::Duration::from_nanos(500));
        let now = WAITED.each_ref().map(|c| c.load(Ordering::Relaxed));
        let since: Vec<u64> = now.iter().zip(before).map(|(n, b)| n - b).collect();
        assert_eq!(since, [2, 800, 1, 500], "every wait, and the layer's own among them");
    }

    /// The enqueue's time and bytes are summed for the frame line, and
    /// each of the feed's counts reaches the minute line at its place.
    #[test]
    fn the_enqueues_time_and_the_waits_reach_the_minute_line_at_their_places() {
        use crate::copyshare::{FED, FED_ENQUEUE, FED_MET, FED_OVERLAP, FED_STAGED, FED_TIMED, FED_WAITED};
        let _counted = counted();
        let before = ENQUEUE.each_ref().map(|c| c.load(Ordering::Relaxed));
        enqueue_took(1_500, 4096);
        enqueue_took(500, 64);
        let now = ENQUEUE.each_ref().map(|c| c.load(Ordering::Relaxed));
        assert_eq!([now[0] - before[0], now[1] - before[1]], [2_000, 4_160]);
        let fed = fed_minute([1, 2, 3], [4, 5, 6, 20, 21], [13, 14, 15], [7, 8, 9, 10], [11, 12], [16, 17], [18, 19], [22, 23, 24, 25]);
        assert_eq!(fed.len(), FED);
        assert_eq!(fed[..6], [1, 2, 3, 4, 5, 6]);
        assert_eq!(fed[FED_WAITED..FED_WAITED + 4], [7, 8, 9, 10]);
        assert_eq!(fed[FED_ENQUEUE..FED_ENQUEUE + 2], [11, 12]);
        assert_eq!(fed[FED_MET..FED_MET + 3], [13, 14, 15]);
        assert_eq!(fed[FED_STAGED..FED_STAGED + 2], [16, 17]);
        assert_eq!(fed[FED_OVERLAP..FED_OVERLAP + 2], [18, 19]);
        assert_eq!(fed[FED_TIMED..FED_TIMED + 2], [20, 21]);
        assert_eq!(fed[crate::copyshare::FED_BATCHES..], [22, 23, 24, 25]);
        let told: u64 = fed.iter().sum();
        assert_eq!(told, (1..=25).sum::<u64>(), "every count has its place: {fed:?}");
    }

    /// A host buffer for the tests of the copy path: it answers a query
    /// for itself and counts nothing, so it can be cloned, compared and
    /// dropped. Each of the three is a buffer of its own.
    #[repr(C)]
    struct BufferMethods {
        query: unsafe extern "system" fn(*mut std::ffi::c_void, *const u128, *mut *mut std::ffi::c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
        release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    }

    unsafe extern "system" fn buffer_query(this: *mut std::ffi::c_void, _: *const u128, out: *mut *mut std::ffi::c_void) -> i32 {
        // SAFETY: the caller's place for the answer.
        unsafe { *out = this };
        0
    }

    unsafe extern "system" fn buffer_count(_: *mut std::ffi::c_void) -> u32 {
        1
    }

    static BUFFER_METHODS: BufferMethods = BufferMethods { query: buffer_query, add_ref: buffer_count, release: buffer_count };
    static BUFFERS: [&BufferMethods; 3] = [&BUFFER_METHODS; 3];

    fn a_buffer(which: usize) -> ID3D12Resource {
        use windows::core::Interface;
        // SAFETY: an object whose three first methods are all that is called.
        unsafe { ID3D12Resource::from_raw((&raw const BUFFERS[which]).cast_mut().cast()) }
    }

    /// A small generator of the test's own, the same numbers every run.
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) as usize) % n.max(1)
        }
    }

    /// Gathered ranges of `len` bytes at `at`, each of a byte of its own.
    fn gathered(ranges: &[(usize, usize)]) -> Gather {
        let mut gather = Gather::new();
        for (n, &(at, len)) in ranges.iter().enumerate() {
            let title = vec![n as u8 + 1; len];
            gather.take(at, title.as_ptr() as usize, len);
        }
        gather
    }

    /// The copies a flush sends, as `(at, bytes)`, in the order sent.
    fn sent_by(gather: &mut Gather) -> Vec<(usize, Vec<u8>)> {
        let mut sent = Vec::new();
        let runs = gather
            .flush(|at, bytes| {
                sent.push((at, bytes.to_vec()));
                Ok::<(), ()>(())
            })
            .expect("nothing refused");
        assert_eq!(runs, sent.len());
        assert!(gather.is_empty() && gather.bytes.is_empty(), "nothing left once all went");
        sent
    }

    #[test]
    fn gathered_ranges_that_touch_or_overlap_go_as_one_copy_and_a_gap_keeps_two() {
        // Two that touch, one that overlaps both (taken last: its bytes
        // win), one past a gap of a byte.
        let mut gather = gathered(&[(100, 16), (116, 16), (110, 10), (133, 8)]);
        let sent = sent_by(&mut gather);
        assert_eq!(sent.len(), 2, "{sent:?}");
        let mut expect = vec![1u8; 10];
        expect.extend([3u8; 10]);
        expect.extend([2u8; 12]);
        assert_eq!(sent[0], (100, expect));
        assert_eq!(sent[1], (133, vec![4u8; 8]), "a gap of one byte is not filled");
        // One range alone goes as it is.
        assert_eq!(sent_by(&mut gathered(&[(7, 3)])), [(7, vec![1u8; 3])]);
        assert!(sent_by(&mut Gather::new()).is_empty());
    }

    /// Whatever the ranges, the copies sent land, one after the other, the
    /// same bytes as the ranges' own copies one by one would, and touch no
    /// byte that no range took.
    #[test]
    fn gathered_copies_land_what_the_copies_one_by_one_land() {
        let mut lcg = Lcg(0x5eed);
        for round in 0..400 {
            let size = 64 + lcg.below(4096);
            let ranges: Vec<(usize, usize)> =
                (0..1 + lcg.below(40)).map(|_| (lcg.below(size), 1 + lcg.below(GATHER_MOST.min(size / 4 + 1)))).collect();
            let end = ranges.iter().map(|&(at, len)| at + len).max().unwrap();
            let mut one_by_one = vec![0u8; end];
            for (n, &(at, len)) in ranges.iter().enumerate() {
                one_by_one[at..at + len].fill(n as u8 + 1);
            }
            let mut gathered_copies = vec![0u8; end];
            let sent = sent_by(&mut gathered(&ranges));
            for (at, bytes) in &sent {
                assert!(bytes.iter().all(|&b| b != 0), "round {round}: a byte no range took went up");
                gathered_copies[*at..*at + bytes.len()].copy_from_slice(bytes);
            }
            assert_eq!(gathered_copies, one_by_one, "round {round}: {ranges:?}");
            assert!(sent.len() <= ranges.len());
            // The copies sent are apart: their order does not matter.
            let mut spans: Vec<(usize, usize)> = sent.iter().map(|(at, b)| (*at, at + b.len())).collect();
            spans.sort_unstable();
            assert!(spans.windows(2).all(|w| w[0].1 < w[1].0), "round {round}: {spans:?}");
        }
    }

    /// A flush refused part way keeps the runs not sent, in the order
    /// taken; the next flush sends them, and the two together land what
    /// the copies one by one land.
    #[test]
    fn a_gathering_refused_part_way_keeps_the_rest_for_the_next() {
        let ranges = [(0, 8), (40, 8), (44, 8), (80, 4), (4, 2)];
        let mut gather = gathered(&ranges);
        let mut sent = Vec::new();
        let refused = gather.flush(|at, bytes| {
            if !sent.is_empty() {
                return Err("no upload memory");
            }
            sent.push((at, bytes.to_vec()));
            Ok(())
        });
        assert_eq!(refused, Err((1, "no upload memory")));
        assert_eq!(sent, [(0, vec![1, 1, 1, 1, 5, 5, 1, 1])]);
        assert_eq!(
            gather.writes.iter().map(|w| (w.at, w.len)).collect::<Vec<_>>(),
            [(40, 8), (44, 8), (80, 4)],
            "the rest, in the order taken"
        );
        assert_eq!(gather.bytes.len(), 20);
        sent.extend(sent_by(&mut gather));
        assert_eq!(sent[1..], [(40, [vec![2u8; 4], vec![3u8; 8]].concat()), (80, vec![4u8; 4])]);
    }

    /// With the gathering, short ranges are queued only ahead of a longer
    /// one, which goes behind them, and at a drain, which takes them all;
    /// every byte as the title held it when announced.
    #[test]
    fn gathered_ranges_are_queued_ahead_of_a_longer_one_and_at_a_drain() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let arena = an_arena(&LOCK);
        let title = leaked(16_384, |i| (i * 13 + 5) as u8);
        let start = title.as_ptr() as usize;
        let mut made: Option<Made> = None;
        {
            let mut feed = LOCK.lock().unwrap();
            feed.gather = Some(Gather::new());
            assert!(feed.queue(start, start + 100, start + 356, &mut made).is_ok());
            assert!(feed.queue(start, start + 356, start + 400, &mut made).is_ok());
            assert!(feed.queued.is_empty(), "short ranges are gathered, not queued");
            // A longer range overlapping them: queued behind them.
            assert!(feed.queue(start, start, start + 5000, &mut made).is_ok());
            assert_eq!(as_queued(&feed.queued), [(100, 300, Some(0), 16, 1), (0, 5000, Some(0), 320, 1)]);
            assert_eq!(&arena[16..316], &title[100..400]);
            assert_eq!(&arena[320..5320], &title[..5000]);
            // Two more short ones, apart: gathered until the drain.
            assert!(feed.queue(start, start + 8000, start + 8100, &mut made).is_ok());
            assert!(feed.queue(start, start + 6000, start + 6010, &mut made).is_ok());
            assert_eq!(feed.queued.len(), 2);
        }
        let (taken, ()) = drained(&LOCK, &FLIGHT, false, 1, |_| Some(())).expect("all of it");
        let lie: Vec<(u64, u64)> = taken.iter().map(|q| (q.at, q.len)).collect();
        assert_eq!(lie, [(100, 300), (0, 5000), (6000, 10), (8000, 100)], "by where they go once gathered");
        for q in &taken[2..] {
            let (at, len, off) = (q.at as usize, q.len as usize, q.offset as usize);
            assert_eq!(&arena[off..off + len], &title[at..at + len]);
        }
        let feed = LOCK.lock().unwrap();
        assert!(feed.queued.is_empty() && feed.gather.as_ref().is_some_and(Gather::is_empty));
    }

    /// Without the gathering (the default), nothing is gathered: a short
    /// range is queued at once, as before.
    #[test]
    fn without_the_gathering_a_short_range_is_queued_at_once() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let _arena = an_arena(&LOCK);
        let title = leaked(1024, |i| i as u8);
        let start = title.as_ptr() as usize;
        let mut feed = LOCK.lock().unwrap();
        assert!(feed.gather.is_none());
        assert!(feed.queue(start, start + 10, start + 20, &mut None).is_ok());
        assert_eq!(as_queued(&feed.queued), [(10, 10, Some(0), 16, 1)]);
    }

    /// The title's long write-back with `LEONIDA_FED_CHANGED`: whole once,
    /// then by what changed; the card's bytes are the title's either way.
    #[test]
    fn a_long_write_back_goes_up_by_what_changed() {
        let _turn = crate::fedchanged::turn();
        const LEN: usize = 12_042_624;
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let arena = an_arena(&LOCK);
        let title = leaked(LEN + 4096, |i| (i / 5) as u8);
        let (start, at) = (title.as_ptr() as usize, title.as_ptr() as usize + 4096);
        let mut feed = LOCK.lock().unwrap();
        let mut changed = crate::fedchanged::Changed::new(false);
        // It came twice already.
        changed.announced(at, at + LEN, false);
        changed.announced(at, at + LEN, false);
        feed.changed = Some(changed);
        let mut card = vec![0u8; LEN + 4096];
        fn title_now(start: usize) -> &'static [u8] {
            // SAFETY: the leaked bytes above, written by this thread alone.
            unsafe { std::slice::from_raw_parts(start as *const u8, LEN + 4096) }
        }
        let write = |at: usize, v: u8| {
            // SAFETY: as above.
            unsafe { (at as *mut u8).write_volatile(v) }
        };
        // Its upload memory is one of its own, made with the lock let go.
        assert!(feed.queue(start, at, at + LEN, &mut None).is_err());
        let own = leaked(LEN, |_| UNWRITTEN);
        let mut made = Some(Made::of_test(a_buffer(1), own.as_mut_ptr(), true, LEN as u64));
        assert!(feed.queue(start, at, at + LEN, &mut made).is_ok());
        assert!(feed.queued.iter().all(|q| q.arena.is_none()) && *own == title_now(start)[4096..]);
        card[4096..].copy_from_slice(own);
        assert_eq!(feed.queued.drain(..).map(|q| (q.at, q.len)).collect::<Vec<_>>(), [(4096, LEN as u64)], "whole");
        let mut sent = |feed: &mut Feed| {
            let copies = std::mem::take(&mut feed.queued);
            for q in &copies {
                let (to, from, len) = (q.at as usize, q.offset as usize, q.len as usize);
                card[to..to + len].copy_from_slice(&arena[from..from + len]);
            }
            let same = card[4096..] == title_now(start)[4096..];
            (copies.iter().map(|q| (q.at, q.len)).collect::<Vec<_>>(), same)
        };
        assert!(feed.queue(start, at, at + LEN, &mut None).is_ok());
        assert_eq!(sent(&mut feed), (vec![], true), "nothing changed");
        write(at + 100, 0xEE);
        write(at + 1_000_000, 0xEE);
        assert!(feed.queue(start, at, at + LEN, &mut None).is_ok());
        assert_eq!(sent(&mut feed), (vec![(4096 + 64, 64), (4096 + 1_000_000, 64)], true));
        // A short range over it goes as before, and then the whole does.
        write(at + 5000, 0xEE);
        assert!(feed.queue(start, at + 4992, at + 5056, &mut None).is_ok());
        assert_eq!(sent(&mut feed).0, [(4096 + 4992, 64)]);
    }

    /// A feed that knows a long write-back of [`LONG`] bytes at `at`, all sent.
    fn that_knows(lock: &'static Mutex<Feed>, at: usize) {
        let mut changed = crate::fedchanged::Changed::new(false);
        for _ in 0..3 {
            changed.announced(at, at + LONG, false);
        }
        changed.whole().expect("readable");
        changed.sent_whole();
        lock.lock().unwrap().changed = Some(changed);
    }

    const LONG: usize = 12_042_624;

    /// With `look` it goes up whole as when off, every time, and is timed.
    #[test]
    fn a_long_write_back_looked_at_goes_up_whole() {
        let _turn = crate::fedchanged::turn();
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let _arena = an_arena(&LOCK);
        let title = leaked(LONG + 64, |i| (i / 5) as u8);
        let at = title.as_ptr() as usize;
        let mut feed = LOCK.lock().unwrap();
        feed.changed = Some(crate::fedchanged::Changed::new(true));
        let own = leaked(LONG, |_| UNWRITTEN);
        for turn in 0..5 {
            assert!(feed.queue_timed(at, at, at + LONG, &mut None).is_err());
            let mut made = Some(Made::of_test(a_buffer(1), own.as_mut_ptr(), true, LONG as u64));
            assert!(feed.queue_timed(at, at, at + LONG, &mut made).is_ok());
            assert_eq!(feed.queued.drain(..).map(|q| (q.at, q.len)).collect::<Vec<_>>(), [(0, LONG as u64)]);
            assert!(*own == title[..LONG]);
            title[turn] ^= 0xFF;
        }
        assert_eq!(feed.changed.as_ref().unwrap().timed_so_far(), 3, "from the third on");
        assert!(feed.queue_timed(at, at + LONG, at + LONG + 64, &mut None).is_ok());
        assert_eq!(feed.changed.as_ref().unwrap().timed_so_far(), 3, "another range is not");
    }

    /// No upload memory for a stretch in the middle: what was queued before
    /// it stays, and asked anew only the rest goes.
    #[test]
    fn a_long_write_back_goes_on_with_the_upload_memory_made_for_it() {
        let _turn = crate::fedchanged::turn();
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let arena = an_arena(&LOCK);
        let title = leaked(LONG, |i| (i / 5) as u8);
        let at = title.as_ptr() as usize;
        that_knows(&LOCK, at);
        // One short stretch, and one longer than an arena's pieces.
        const FROM: usize = 1 << 20;
        const WIDE: usize = 5 << 20;
        title[64] ^= 0xFF;
        title[FROM..FROM + WIDE].iter_mut().for_each(|b| *b ^= 0xFF);
        let mut feed = LOCK.lock().unwrap();
        let mut none = None;
        assert!(feed.queue_timed(at, at, at + LONG, &mut none).is_err());
        assert_eq!(as_queued(&feed.queued), [(64, 64, Some(0), 16, 1)]);
        let own = leaked(WIDE, |_| UNWRITTEN);
        let mut made = Some(Made::of_test(a_buffer(1), own.as_mut_ptr(), true, WIDE as u64));
        assert!(feed.queue_timed(at, at, at + LONG, &mut made).is_ok());
        assert_eq!(as_queued(&feed.queued), [(64, 64, Some(0), 16, 1), (FROM as u64, WIDE as u64, None, 0, 1)]);
        assert_eq!((&arena[16..80], &*own), (&title[64..128], &title[FROM..FROM + WIDE]));
        feed.queued.clear();
        assert!(feed.queue_timed(at, at, at + LONG, &mut None).is_ok());
        assert!(feed.queued.is_empty(), "all of it went");
    }

    /// Bytes not readable behind a stretch already queued: the whole range
    /// goes up behind it, as without the switch.
    #[test]
    fn a_long_write_back_not_all_readable_goes_up_whole() {
        let _turn = crate::fedchanged::turn();
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc, VirtualProtect};
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let _arena = an_arena(&LOCK);
        // SAFETY: fresh pages of the test's own, never freed.
        let at = unsafe { VirtualAlloc(std::ptr::null(), LONG, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        that_knows(&LOCK, at);
        let mut old = 0;
        // SAFETY: as above; one byte of the first page, and a later page shut.
        unsafe {
            (at as *mut u8).write_volatile(7);
            assert_ne!(VirtualProtect((at + (8 << 20)) as *const _, 4096, PAGE_NOACCESS, &mut old), 0);
        }
        let mut feed = LOCK.lock().unwrap();
        assert!(feed.queue_timed(at, at, at + LONG, &mut None).is_err(), "whole: upload memory of its own");
        let own = leaked(LONG, |_| UNWRITTEN);
        let mut made = Some(Made::of_test(a_buffer(1), own.as_mut_ptr(), true, LONG as u64));
        assert!(feed.queue_timed(at, at, at + LONG, &mut made).is_ok());
        let queued: Vec<_> = feed.queued.iter().map(|q| (q.at, q.len)).collect();
        assert_eq!(queued, [(0, 64), (0, LONG as u64)], "behind the stretch");
        // The bytes a feed without the switch sends for such a range.
        static WITHOUT: Mutex<Feed> = Mutex::new(Feed::empty());
        let _arena = an_arena(&WITHOUT);
        let as_before = leaked(LONG, |_| UNWRITTEN);
        let mut made = Some(Made::of_test(a_buffer(1), as_before.as_mut_ptr(), true, LONG as u64));
        assert!(WITHOUT.lock().unwrap().queue_timed(at, at, at + LONG, &mut made).is_ok());
        assert!(*own == *as_before && own[LONG - 1] != UNWRITTEN);
        // SAFETY: as above.
        assert_ne!(unsafe { VirtualProtect((at + (8 << 20)) as *const _, 4096, PAGE_READWRITE, &mut old) }, 0);
        // Readable again: whole once it came three times running, then by
        // what changed.
        for want in [LONG as u64, LONG as u64] {
            feed.queued.clear();
            let mut made = Some(Made::of_test(a_buffer(1), own.as_mut_ptr(), true, LONG as u64));
            assert!(feed.queue_timed(at, at, at + LONG, &mut None).is_err());
            assert!(feed.queue_timed(at, at, at + LONG, &mut made).is_ok());
            assert_eq!(feed.queued.iter().map(|q| q.len).collect::<Vec<_>>(), [want]);
            assert_eq!((own[0], own[1]), (7, 0));
        }
        feed.queued.clear();
        assert!(feed.queue_timed(at, at, at + LONG, &mut None).is_ok());
        assert!(feed.queued.is_empty(), "nothing changed since");
    }

    /// Each send queues what was gathered before it takes the queue, and
    /// the switch is read once, at the first fill.
    #[test]
    fn the_sends_queue_what_was_gathered_first() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let body = |name: &str| {
            let from = code.find(name).unwrap_or_else(|| panic!("{name}"));
            &code[from..from + code[from..].find("\n}\n").expect("its end")]
        };
        for send in ["\npub(crate) fn take_for_send(", "\npub(crate) fn send("] {
            let send = body(send);
            let out = send.find("gathered_out(&FEED, Want::make)").unwrap_or_else(|| panic!("{send}"));
            assert!(out < send.find("drained(").expect("the drain"), "{send}");
        }
        let drain = body("\nfn drained<T>(");
        assert!(drain.find("feed.flush_gathered(").expect("queued in the drain") < drain.find("feed.queued.is_empty()").unwrap());
        assert_eq!(code.matches("crate::perf_flags::fed_gather()").count(), 1);
        let fill = body("\npub(crate) fn fill(");
        assert!(fill.find("GATHERING.store(").expect("decided") < fill.find("RANGE[1].store(").unwrap());
    }
    /// Memory of a test's own that outlives its threads: `len` bytes of
    /// `fill`.
    fn leaked(len: usize, fill: impl Fn(usize) -> u8) -> &'static mut [u8] {
        Box::leak((0..len).map(fill).collect::<Vec<u8>>().into_boxed_slice())
    }

    /// What upload memory not yet written holds in these tests.
    const UNWRITTEN: u8 = 0x5A;

    /// An arena of the test's own for `lock`'s feed, current from now on
    /// (16 bytes of it are cut and stay waiting, so it is never used
    /// again from its start): where its bytes are.
    fn an_arena(lock: &'static Mutex<Feed>) -> &'static [u8] {
        let arena = leaked(Made::ARENA as usize, |_| UNWRITTEN);
        let made = Made::of_test(a_buffer(0), arena.as_mut_ptr(), false, Made::ARENA);
        assert!(lock.lock().unwrap().staging.cut_with(16, made).is_ok());
        arena
    }

    /// No upload memory can be made.
    fn no_make(_: Want) -> Option<Made> {
        None
    }

    /// A copy as queued: where it goes, its bytes, its arena, where its
    /// upload memory begins there, the cuts joined in it.
    fn as_queued(queued: &[Queued]) -> Vec<(u64, u64, Option<usize>, u64, u32)> {
        queued.iter().map(|q| (q.at, q.len, q.arena, q.offset, q.pieces)).collect()
    }

    /// Upload memory is reserved and the copy queued in the lock section;
    /// the bytes are not there until the write is run.
    #[test]
    fn a_reserved_range_is_queued_under_the_lock_and_written_after_it() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let arena = an_arena(&LOCK);
        let title: Vec<u8> = (0..8192u32).map(|i| (i * 7 + 3) as u8).collect();
        let start = title.as_ptr() as usize;
        let mut made: Option<Made> = None;
        let mut feed = LOCK.lock().unwrap();
        let take = feed.reserve(start, start + 100, start + 356, &mut made).ok().expect("cut from the arena");
        assert_eq!(as_queued(&feed.queued), [(100, 256, Some(0), 16, 1)], "the copy is queued");
        assert!(arena.iter().all(|&b| b == UNWRITTEN), "and its upload memory not written yet");
        assert_eq!((take.src, take.dst as usize, take.len), (start + 100, arena.as_ptr() as usize + 16, 256));
        take.run();
        assert_eq!(&arena[16..272], &title[100..356]);
        assert!(arena[..16].iter().chain(&arena[272..]).all(|&b| b == UNWRITTEN));
        // A range over what an arena's piece may be wants a buffer of its own, and nothing is queued for it.
        assert!(feed.reserve(start, start, start + (5 << 20), &mut made).is_err());
        assert_eq!(feed.queued.len(), 1);
    }

    thread_local! {
        /// How often this thread's writer stopped between its lock section
        /// and its writes ([`AFTER_LOCK`]).
        static STOPS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn stop_counted() {
        STOPS.set(STOPS.get() + 1);
    }

    /// The announcements of the two tests below over `title`, whose
    /// bytes `[5000, 6000)` the card owns: two that touch (one copy), one
    /// apart, one over the card's own range (two pieces, the middle
    /// refused), one that wants a buffer of its own. The answer: the queue
    /// after them, and the feed's counts they added (but the lock's time).
    fn announced(into: &Into, title: &'static [u8], own: &'static [u8]) -> (Vec<(u64, u64, Option<usize>, u64, u32)>, Vec<u64>) {
        let start = title.as_ptr() as usize;
        into.lock.lock().unwrap().cards_own = vec![(start + 5000, start + 6000)];
        let before = COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed));
        let span = |_: &Feed| Some((start, start + title.len()));
        let make = |_: Want| Some(Made::of_test(a_buffer(1), own.as_ptr().cast_mut(), true, own.len() as u64));
        for (from, len, event) in [
            (100, 256, Event::WriteBack),
            (356, 256, Event::WriteBack),
            (3000, 10, Event::TransientKick),
            (4500, 2000, Event::Flip),
            (1 << 20, own.len(), Event::TransientRelease),
        ] {
            written_into(into, span, make, start + from, len, event);
        }
        let now = COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed));
        let mut added: Vec<u64> = now.iter().zip(before).map(|(n, b)| n - b).collect();
        added[HELD_NS] = 0;
        (as_queued(&into.lock.lock().unwrap().queued), added)
    }

    /// Written after the lock, an announcement queues the same copies of
    /// the same bytes and counts the same as one written under it.
    #[test]
    fn unlocked_staging_lands_the_same_queue_and_bytes_as_locked() {
        static LOCKS: [Mutex<Feed>; 2] = [const { Mutex::new(Feed::empty()) }; 2];
        static FLIGHTS: [WritesInFlight; 2] = [const { WritesInFlight::new() }; 2];
        let _counted = counted();
        let title: &'static [u8] = leaked(6 << 20, |i| (i * 13 + i / 4096 + 5) as u8);
        let own_len = (4 << 20) + 4096;
        let mut ran = Vec::new();
        for (i, unlocked) in [false, true].into_iter().enumerate() {
            let arena = an_arena(&LOCKS[i]);
            let own: &'static [u8] = leaked(own_len, |_| UNWRITTEN);
            let into = Into { lock: &LOCKS[i], flight: &FLIGHTS[i], unlocked, noted: None, staged: &STAGED };
            STOPS.set(0);
            AFTER_LOCK.set(Some(stop_counted));
            let (queued, added) = announced(&into, title, own);
            AFTER_LOCK.set(None);
            assert_eq!(STOPS.get() > 0, unlocked, "only the unlocked body writes after its lock section");
            assert!(!FLIGHTS[i].any(0) && !FLIGHTS[i].any(1), "no write is left in flight");
            ran.push((queued, added, arena, own));
        }
        let (locked, unlocked) = (&ran[0], &ran[1]);
        // One copy of the two that touch, one apart, two around the card's own bytes, one buffer of its own.
        assert_eq!(
            locked.0,
            [
                (100, 512, Some(0), 16, 2),
                (3000, 10, Some(0), 528, 1),
                (4500, 500, Some(0), 544, 1),
                (6000, 500, Some(0), 1056, 1),
                (1 << 20, own_len as u64, None, 0, 1)
            ]
        );
        assert_eq!(unlocked.0, locked.0, "the same copies queued");
        assert_eq!(unlocked.1, locked.1, "the same counts");
        assert!(unlocked.2 == locked.2, "the same bytes in the arena");
        assert_eq!(&unlocked.2[16..528], &title[100..612]);
        assert_eq!(&unlocked.2[1056..1556], &title[6000..6500]);
        assert!(unlocked.3 == &title[1 << 20..(1 << 20) + own_len], "the buffer of its own holds the range");
        assert!(locked.3 == unlocked.3);
    }

    /// A writer stopped between its lock section and its write, until
    /// `go` (a test's own flag); `at` says it is there.
    fn stopped(at: &'static AtomicBool, go: &'static AtomicBool) {
        at.store(true, Ordering::SeqCst);
        while !go.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
    }

    /// A send to the copy queue goes after the write of every copy it
    /// takes: with the writer stopped before its write, the drain blocks,
    /// and returns once the bytes are in upload memory.
    #[test]
    fn a_drain_waits_for_a_staging_write_that_was_reserved_before_it() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static AT: AtomicBool = AtomicBool::new(false);
        static GO: AtomicBool = AtomicBool::new(false);
        static DRAINED: AtomicBool = AtomicBool::new(false);
        let _counted = counted();
        let arena = an_arena(&LOCK);
        let title: &'static [u8] = leaked(8192, |i| (i * 7 + 3) as u8);
        let start = title.as_ptr() as usize;
        let met = MET.each_ref().map(|c| c.load(Ordering::Relaxed));
        let writer = std::thread::spawn(move || {
            AFTER_LOCK.set(Some(|| stopped(&AT, &GO)));
            let into = Into { lock: &LOCK, flight: &FLIGHT, unlocked: true, noted: None, staged: &STAGED };
            written_into(&into, |_| Some((start, start + 8192)), no_make, start + 100, 256, Event::WriteBack);
        });
        assert!(until(|| AT.load(Ordering::SeqCst)), "the writer did not reach the end of its lock section");
        assert!(arena.iter().all(|&b| b == UNWRITTEN), "the copy is queued and its upload memory not written");
        let drain = std::thread::spawn(|| {
            let taken = drained(&LOCK, &FLIGHT, true, 1, |_| Some(()));
            DRAINED.store(true, Ordering::SeqCst);
            taken.map(|(queued, ())| as_queued(&queued))
        });
        until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || DRAINED.load(Ordering::SeqCst));
        assert!(!DRAINED.load(Ordering::SeqCst), "the drain took a copy whose upload memory is not written");
        assert!(arena.iter().all(|&b| b == UNWRITTEN));
        GO.store(true, Ordering::SeqCst);
        let queued = drain.join().expect("the drain").expect("a copy was queued");
        assert_eq!(queued, [(100, 256, Some(0), 16, 1)]);
        assert_eq!(&arena[16..272], &title[100..356], "written before the drain came back");
        writer.join().expect("the writer");
        let now = MET.each_ref().map(|c| c.load(Ordering::Relaxed));
        assert_eq!([now[0] - met[0], now[1] - met[1]], [1, 1], "one drain flipped, and found a write");
        assert!(now[2] > met[2], "its wait is timed");
    }

    /// A drain that finds nothing queued flips nothing and waits for
    /// nothing; a writer that reserves after a drain took the queue is in
    /// the slot that drain opened, not in the one it waits out, and the
    /// next drain waits for it.
    #[test]
    fn a_writer_that_reserves_after_a_drain_took_the_queue_is_left_to_the_next_drain() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static AT: AtomicBool = AtomicBool::new(false);
        static GO: AtomicBool = AtomicBool::new(false);
        static DRAINED: AtomicBool = AtomicBool::new(false);
        let _counted = counted();
        let arena = an_arena(&LOCK);
        let title: &'static [u8] = leaked(8192, |i| (i * 11 + 1) as u8);
        let start = title.as_ptr() as usize;
        let span = move |_: &Feed| Some((start, start + 8192));
        let into = || Into { lock: &LOCK, flight: &FLIGHT, unlocked: true, noted: None, staged: &STAGED };
        let first = FLIGHT.slot();
        assert!(drained(&LOCK, &FLIGHT, true, 1, |_| Some(())).is_none());
        assert_eq!(FLIGHT.slot(), first, "a drain with nothing queued does not flip");
        written_into(&into(), span, no_make, start + 100, 256, Event::WriteBack);
        assert_eq!(FLIGHT.slot(), first, "a writer does not flip");
        let taken = drained(&LOCK, &FLIGHT, true, 2, |_| Some(())).expect("one copy queued");
        assert_eq!(as_queued(&taken.0), [(100, 256, Some(0), 16, 1)]);
        assert_eq!(FLIGHT.slot(), first ^ 1, "a drain that takes copies flips");
        let writer = std::thread::spawn(move || {
            AFTER_LOCK.set(Some(|| stopped(&AT, &GO)));
            written_into(&into(), span, no_make, start + 1000, 64, Event::WriteBack);
        });
        assert!(until(|| AT.load(Ordering::SeqCst)), "the writer did not reach the end of its lock section");
        assert!(!FLIGHT.any(first) && FLIGHT.any(first ^ 1), "it is in the slot the drain before opened");
        assert_eq!(FLIGHT.wait(first), (false, 0), "the drain before has nothing of it to wait for");
        let drain = std::thread::spawn(|| {
            let taken = drained(&LOCK, &FLIGHT, true, 3, |_| Some(()));
            DRAINED.store(true, Ordering::SeqCst);
            taken.map(|(queued, ())| as_queued(&queued))
        });
        until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || DRAINED.load(Ordering::SeqCst));
        assert!(!DRAINED.load(Ordering::SeqCst), "the next drain took its copy unwritten");
        GO.store(true, Ordering::SeqCst);
        assert_eq!(drain.join().expect("the drain").expect("its copy"), [(1000, 64, Some(0), 272, 1)]);
        assert_eq!(&arena[272..336], &title[1000..1064]);
        writer.join().expect("the writer");
        assert_eq!(FLIGHT.slot(), first, "flipped back");
    }

    /// Eight threads announce ranges apart at once while a ninth drains:
    /// every copy a drain takes has its bytes in upload memory when the
    /// drain comes back, and every range announced is taken once.
    #[test]
    fn eight_threads_announcing_apart_ranges_at_once_queue_and_land_every_byte() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static DONE: AtomicBool = AtomicBool::new(false);
        const EACH: usize = 400;
        const PIECE: usize = 1024;
        let _counted = counted();
        let arena = an_arena(&LOCK);
        let title: &'static [u8] = leaked(8 * EACH * PIECE, |i| (i * 31 + i / 977 + 7) as u8);
        let start = title.as_ptr() as usize;
        let writers: Vec<_> = (0..8)
            .map(|t| {
                std::thread::spawn(move || {
                    let into = Into { lock: &LOCK, flight: &FLIGHT, unlocked: true, noted: None, staged: &STAGED };
                    for i in 0..EACH {
                        // (Lengths of every size up to the piece, the larger ones timed.)
                        let (at, len) = ((t * EACH + i) * PIECE, 1 + (i * 37 + t) % PIECE);
                        written_into(&into, |_| Some((start, start + title.len())), no_make, start + at, len, Event::WriteBack);
                    }
                })
            })
            .collect();
        let drain = std::thread::spawn(move || {
            let (mut bytes, mut copies, mut number) = (0usize, 0usize, 0u64);
            loop {
                let last = DONE.load(Ordering::SeqCst);
                number += 1;
                if let Some((queued, ())) = drained(&LOCK, &FLIGHT, true, number, |_| Some(())) {
                    for q in &queued {
                        let (at, len, offset) = (q.at as usize, q.len as usize, q.offset as usize);
                        assert!(arena[offset..offset + len] == title[at..at + len], "a copy of {len} bytes to {at:#x} was taken before its bytes were written");
                        bytes += len;
                        copies += q.pieces as usize;
                    }
                } else if last {
                    return (bytes, copies);
                }
            }
        });
        for writer in writers {
            writer.join().expect("a writer");
        }
        DONE.store(true, Ordering::SeqCst);
        let (bytes, copies) = drain.join().expect("the drain");
        let announced: usize = (0..8).flat_map(|t| (0..EACH).map(move |i| 1 + (i * 37 + t) % PIECE)).sum();
        assert_eq!((bytes, copies), (announced, 8 * EACH));
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    /// Where a range wants upload memory not yet made, what the section
    /// reserved before it is written, and the writer has left the count,
    /// before the memory is made: making it may wait on the host, and a
    /// drain must not wait behind that.
    #[test]
    fn a_range_that_wants_upload_memory_writes_what_was_reserved_before_it_lets_go() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static MAKES: AtomicU64 = AtomicU64::new(0);
        let arena = an_arena(&LOCK);
        let title: &'static [u8] = leaked(6 << 20, |i| (i * 3 + i / 4096 + 9) as u8);
        let own: &'static [u8] = leaked((4 << 20) + 16, |_| UNWRITTEN);
        let start = title.as_ptr() as usize;
        // The card's own bytes split the announcement: a small piece, then one that wants a buffer of its own.
        LOCK.lock().unwrap().cards_own = vec![(start + 4096, start + 8192)];
        let into = Into { lock: &LOCK, flight: &FLIGHT, unlocked: true, noted: None, staged: &STAGED };
        let make = |_: Want| {
            MAKES.fetch_add(1, Ordering::SeqCst);
            assert_eq!(&arena[16..4112], &title[..4096], "the piece reserved before is written before memory is made");
            assert!(!FLIGHT.any(0) && !FLIGHT.any(1), "and its writer is out of the count");
            assert!(LOCK.try_lock().is_ok(), "with the lock let go");
            Some(Made::of_test(a_buffer(1), own.as_ptr().cast_mut(), true, own.len() as u64))
        };
        written_into(&into, |_| Some((start, start + title.len())), make, start, 8192 + own.len(), Event::WriteBack);
        assert_eq!(MAKES.load(Ordering::SeqCst), 1);
        assert!(own == &title[8192..8192 + own.len()]);
        assert_eq!(as_queued(&LOCK.lock().unwrap().queued), [(0, 4096, Some(0), 16, 1), (8192, own.len() as u64, None, 0, 1)]);
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    /// Where Windows has no upload memory, what went up before the range that wanted some stays queued, and the rest of
    /// the announcement is named, to be announced again: before, the card kept the old bytes for good.
    #[test]
    fn what_finds_no_upload_memory_is_named_and_not_lost() {
        static LOCKS: [Mutex<Feed>; 2] = [const { Mutex::new(Feed::empty()) }; 2];
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let _counted = counted();
        let title: &'static [u8] = leaked(6 << 20, |i| (i * 3 + i / 4096 + 9) as u8);
        let own: &'static [u8] = leaked((4 << 20) + 16, |_| UNWRITTEN);
        let start = title.as_ptr() as usize;
        for (lock, unlocked) in LOCKS.iter().zip([false, true]) {
            an_arena(lock);
            lock.lock().unwrap().cards_own = vec![(start + 4096, start + 8192)];
            let into = Into { lock, flight: &FLIGHT, unlocked, noted: None, staged: &STAGED };
            let span = |_: &Feed| Some((start, start + title.len()));
            let whole = 8192 + own.len();
            // The second piece wants a buffer of its own, and there is none.
            let left = written_into(&into, span, |_| None, start, whole, Event::Material);
            assert_eq!(left, Some((start + 8192, start + whole)), "unlocked: {unlocked}");
            assert_eq!(as_queued(&lock.lock().unwrap().queued), [(0, 4096, Some(0), 16, 1)]);
            // Said again with memory there, it goes up whole.
            let (from, to) = left.unwrap();
            let make = |_: Want| Some(Made::of_test(a_buffer(1), own.as_ptr().cast_mut(), true, own.len() as u64));
            assert_eq!(written_into(&into, span, make, from, to - from, Event::Flip), None);
            assert!(own == &title[8192..whole]);
            // SAFETY: written by `written_into` alone, which is over.
            unsafe { std::ptr::write_bytes(own.as_ptr().cast_mut(), UNWRITTEN, own.len()) };
        }
    }

    /// The ranges missed are announced once a flip, those that touch as one, until one finds no memory again: it notes
    /// itself, and those behind it are kept for the next.
    #[test]
    fn missed_ranges_wait_for_the_next_flip_until_there_is_memory() {
        let missed = Mutex::new(vec![(500, 600), (100, 200), (150, 300), (800, 900)]);
        let any = AtomicBool::new(true);
        let mut said = Vec::new();
        announce_missed(&missed, &any, |from, to| {
            said.push((from, to));
            if from == 500 {
                missed.lock().unwrap().push((from + 50, to));
                any.store(true, Ordering::Release);
            }
        });
        assert_eq!(said, [(100, 300), (500, 600)]);
        assert_eq!(*missed.lock().unwrap(), [(550, 600), (800, 900)]);
        said.clear();
        announce_missed(&missed, &any, |from, to| said.push((from, to)));
        assert_eq!(said, [(550, 600), (800, 900)]);
        assert!(missed.lock().unwrap().is_empty());
        announce_missed(&missed, &any, |_, _| unreachable!("nothing is missed any more"));
    }

    /// Writes into upload memory go outside the lock only where the heap
    /// is fed by copies, the switch was asked and the check keeps no
    /// model; a heap asked in place and refused there is fed by copies and
    /// takes it.
    #[test]
    fn the_copy_paths_writes_leave_the_lock_only_when_asked_fed_by_copies_and_unchecked() {
        let asked = Asked { stage_unlocked: true, ..Asked::default() };
        for in_place in [false, true] {
            for checking in [false, true] {
                assert!(!mode_of(in_place, checking, Asked::default()).stage_unlocked, "not asked");
                assert_eq!(mode_of(in_place, checking, asked).stage_unlocked, !in_place && !checking, "in place {in_place}, checking {checking}");
            }
        }
    }

    /// With the check, an announcement takes its bytes under the lock
    /// whatever was decided: the model has one writer.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn with_the_check_the_copy_path_stays_under_the_lock() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let arena = an_arena(&LOCK);
        let title: &'static [u8] = leaked(8192, |i| (i * 7 + 3) as u8);
        let start = title.as_ptr() as usize;
        LOCK.lock().unwrap().model = Some(vec![0; 8192]);
        STOPS.set(0);
        AFTER_LOCK.set(Some(stop_counted));
        let into = Into { lock: &LOCK, flight: &FLIGHT, unlocked: true, noted: None, staged: &STAGED };
        written_into(&into, |_| Some((start, start + 8192)), no_make, start + 100, 256, Event::WriteBack);
        AFTER_LOCK.set(None);
        assert_eq!(STOPS.get(), 0, "no write after the lock section");
        assert_eq!(&arena[16..272], &title[100..356]);
        assert_eq!(&LOCK.lock().unwrap().model.as_ref().expect("the model")[100..356], &title[100..356]);
    }

    /// The order the copy path's guard stands on, held in the text: a
    /// writer lets the lock go before its first write and leaves the count
    /// after its last, before upload memory is made; a drain flips in its
    /// lock section and waits after it; both sends drain through it.
    #[test]
    fn the_copy_paths_writes_and_drains_keep_their_order() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let body = |name: &str| {
            let from = code.find(name).unwrap_or_else(|| panic!("{name}"));
            &code[from..from + code[from..].find("\n}\n").expect("its end")]
        };
        let written = body("\nfn written_into(");
        let at = |what: &str| written.rfind(what).unwrap_or_else(|| panic!("`{what}` in {written}"));
        assert_eq!(written.matches("takes.run()").count(), 1, "{written}");
        assert_eq!(written.matches("into.flight.enter_at(slot)").count(), 1, "the locked entry, at the slot read under the lock: {written}");
        assert!(written.find("into.flight.slot()").expect("the slot read") < written.find("feed.reserve(").expect("the reserve"));
        assert!(at("into.flight.enter_at(slot)") < at("drop(feed);"), "entered under the lock");
        assert!(at("drop(feed);") < at("takes.run()"), "written after the lock is let go");
        assert!(at("takes.run()") < at("drop(guard);"), "in the count until written");
        assert!(at("drop(guard);") < at("make(want)"), "out of the count before memory is made");
        let drain = body("\nfn drained<T>(");
        let at = |what: &str| drain.find(what).unwrap_or_else(|| panic!("`{what}` in {drain}"));
        assert_eq!(drain.matches("flight.flip()").count(), 1, "{drain}");
        assert!(at("feed.queued.is_empty()") < at("flight.flip()"), "nothing queued: no flip");
        assert!(at("flight.flip()") < at("std::mem::take(&mut feed.queued)"), "flipped before the queue is taken");
        assert!(at("std::mem::take(&mut feed.queued)") < at("fedsame::taken()"), "what is announced later goes with the next send");
        assert!(at("fedsame::taken()") < at("drop(feed);"), "told under the lock");
        assert!(at("drop(feed);") < at("flight.wait(old)"), "the wait is after the lock section");
        for send in ["\npub(crate) fn take_for_send(", "\npub(crate) fn send("] {
            let send = body(send);
            assert_eq!(send.matches("drained(&FEED, &IN_FLIGHT, unlocked, number, card_buffer_of)").count(), 1, "{send}");
            assert!(!send.contains("feed()") && !send.contains("FEED.lock()"), "{send}");
        }
        let fill = body("\npub(crate) fn fill(");
        assert_eq!(fill.matches("crate::perf_flags::fed_stage_unlocked()").count(), 1, "{fill}");
        assert!(fill.find("STAGE_UNLOCKED.store(").expect("the mode set") < fill.find("RANGE[1].store(").expect("the range"), "set before the range is published");
    }

    /// Two writers of the same bytes in flight are counted, with the bytes
    /// they share; ranges apart are not, and a writer that is done is no
    /// longer met.
    #[test]
    fn two_writes_of_one_range_in_flight_are_counted_with_the_card_times() {
        static HERE: [Noted; IN_FLIGHT_SHARDS] = [const { Noted([const { AtomicUsize::new(0) }; 2]) }; IN_FLIGHT_SHARDS];
        assert_eq!(std::mem::align_of::<Noted>(), 128);
        assert_eq!(note(&HERE, 0, 100, 200), None);
        assert_eq!(note(&HERE, 1, 150, 400), Some(50));
        assert_eq!(note(&HERE, 2, 500, 600), None, "apart");
        assert_eq!(note(&HERE, 3, 0, 1000), Some(100 + 250 + 100), "every line it meets");
        unnote(&HERE, 0);
        unnote(&HERE, 3);
        assert_eq!(note(&HERE, 4, 100, 160), Some(10), "the first is done: the second alone is met");
        assert_eq!(note(&HERE, 1, 150, 400), Some(10), "a writer is not held against its own line");

        // Through an announcement: a writer stopped before its write, and
        // a second one of bytes it shares.
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static THERE: [Noted; IN_FLIGHT_SHARDS] = [const { Noted([const { AtomicUsize::new(0) }; 2]) }; IN_FLIGHT_SHARDS];
        static AT: AtomicBool = AtomicBool::new(false);
        static GO: AtomicBool = AtomicBool::new(false);
        let _counted = counted();
        let _arena = an_arena(&LOCK);
        let title: &'static [u8] = leaked(8192, |i| i as u8);
        let start = title.as_ptr() as usize;
        let span = move |_: &Feed| Some((start, start + 8192));
        static MET_THERE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
        let into = || Into { lock: &LOCK, flight: &FLIGHT, unlocked: true, noted: Some(Notes { lines: &THERE, met: &MET_THERE }), staged: &STAGED };
        let before = [0u64; 2];
        let first = std::thread::spawn(move || {
            AFTER_LOCK.set(Some(|| stopped(&AT, &GO)));
            written_into(&into(), span, no_make, start + 100, 300, Event::WriteBack);
        });
        assert!(until(|| AT.load(Ordering::SeqCst) && THERE.iter().any(|n| n.0[1].load(Ordering::SeqCst) != 0)), "the first writer's range is not noted");
        let firsts = THERE.iter().position(|n| n.0[1].load(Ordering::SeqCst) != 0).expect("the first writer's line");
        // (A second writer on another line than the first's: lines are
        // dealt in turn, so one of a few threads has another.)
        let second = (0..20).any(|_| {
            std::thread::spawn(move || {
                let apart = my_inflight_shard() != firsts;
                if apart {
                    written_into(&into(), span, no_make, start + 300, 300, Event::WriteBack);
                }
                apart
            })
            .join()
            .expect("a second writer")
        });
        assert!(second, "no thread was dealt another line");
        GO.store(true, Ordering::SeqCst);
        first.join().expect("the first writer");
        let now = MET_THERE.each_ref().map(|c| c.load(Ordering::Relaxed));
        assert_eq!([now[0] - before[0], now[1] - before[1]], [1, 100], "the second met the first over 100 bytes");
        assert!(THERE.iter().all(|n| n.0[0].load(Ordering::SeqCst) == 0 && n.0[1].load(Ordering::SeqCst) == 0), "every line is cleared");
    }

    /// A section of the lock that writes in place is in the count of
    /// writes in flight from its first write until its fence has run: a
    /// submission that begins meanwhile finds it. One that wrote nothing in
    /// place (fed by copies, or nothing at all) enters nothing.
    #[test]
    fn a_lock_section_that_writes_in_place_is_in_flight_until_its_fence() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static COPIES: Mutex<Feed> = Mutex::new(Feed::empty());
        let _counted = counted();
        let title: Vec<u8> = (0..8192u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut card_memory = vec![0xAAu8; 8192];
        let start = title.as_ptr() as usize;
        let slot = IN_FLIGHT.slot();
        let flying = || IN_FLIGHT.any(slot) || IN_FLIGHT.any(slot ^ 1);
        let fences = crate::cardwrite::FENCES.get();
        let mut made: Option<Made> = None;
        {
            let mut feed = Held(LOCK.lock().unwrap());
            feed.inplace = Some(over(&mut card_memory));
            assert!(!flying(), "a section that wrote nothing yet is not in flight");
            assert!(feed.queue(start, start + 100, start + 356, &mut made).is_ok());
            assert!(IN_FLIGHT.any(slot), "in flight from its first write");
            assert!(feed.queue(start, start + 1000, start + 1064, &mut made).is_ok());
            assert_eq!(crate::cardwrite::FENCES.get(), fences);
        }
        assert_eq!(crate::cardwrite::FENCES.get(), fences + 1);
        assert!(!flying(), "out of the count once the section has fenced and ended");
        drop(Held(LOCK.lock().unwrap()));
        assert!(!flying(), "a section that wrote nothing enters nothing");
        // Fed by copies: nothing of a section is in this count.
        let _arena = an_arena(&COPIES);
        {
            let mut feed = Held(COPIES.lock().unwrap());
            assert!(feed.queue(start, start + 100, start + 356, &mut made).is_ok());
            assert!(!flying() && feed.entered.is_none(), "a copy queued is not a write in place");
        }
        assert_eq!(crate::cardwrite::FENCES.get(), fences + 1);
    }

    /// The store fence runs before the section leaves the count: a
    /// submission that waited for it finds the stores on the bus.
    #[test]
    fn the_fence_runs_before_the_section_leaves_the_count() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let from = code.find("\nimpl Drop for Held {\n").expect("the lock's end");
        let drop = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        let fence = drop.find("crate::cardwrite::fence();").expect("the fence");
        let left = drop.find("self.0.entered.take()").expect("the section leaves the count");
        assert!(fence < left, "{drop}");
        assert_eq!(drop.matches("self.0.entered.take()").count(), 1, "{drop}");
        let from = code.find("\n    fn write_in_place(").expect("the write in place");
        let write = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        let entered = write.find("IN_FLIGHT.enter()").expect("the section enters the count");
        assert!(entered < write.find("card.write(").expect("the checked write"), "{write}");
        assert!(entered < write.find("card.write_known(").expect("the write"), "{write}");
    }

    /// Only writes of 4,096 bytes or more are timed: the clock does not
    /// weigh on the small ones.
    #[test]
    fn only_writes_of_4096_bytes_or_more_are_timed() {
        let _counted = counted();
        let title: Vec<u8> = (0..16384u32).map(|i| (i * 5 + 1) as u8).collect();
        let mut card_memory = vec![0xAAu8; 16384];
        let mut feed = Feed::empty();
        feed.inplace = Some(over(&mut card_memory));
        let mut made: Option<Made> = None;
        let start = title.as_ptr() as usize;
        assert!(feed.queue(start, start + 16, start + 80, &mut made).is_ok());
        assert_eq!(feed.wrote, [1, 64, 0, 0, 0], "a small write is not timed");
        assert!(feed.queue(start, start + 4096, start + 8191, &mut made).is_ok());
        assert_eq!(feed.wrote, [2, 64 + 4095, 0, 0, 0], "one byte under the least");
        assert!(feed.queue(start, start + 8192, start + 16384, &mut made).is_ok());
        assert_eq!(feed.wrote[..4], [3, 64 + 4095 + 8192, 0, 8192]);
        assert!(feed.wrote[4] > 0, "its time: {} ns", feed.wrote[4]);
        assert_eq!(&card_memory[8192..], &title[8192..]);
    }

    /// Ahead of a submission's lists: nothing until the heap is written
    /// in place; then the count is flipped and what was found is counted,
    /// without a wait unless it is asked.
    #[test]
    fn before_lists_counts_a_write_in_flight_and_does_nothing_until_the_feed_is_in_place() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let _counted = counted();
        let met = || MET.each_ref().map(|c| c.load(Ordering::Relaxed));
        let before = met();
        let since = || {
            let now = met();
            [now[0] - before[0], now[1] - before[1], now[2] - before[2]]
        };
        let slot = FLIGHT.slot();
        lists_met(&FLIGHT, false, false);
        lists_met(&FLIGHT, false, true);
        assert_eq!((since(), FLIGHT.slot()), ([0, 0, 0], slot), "fed by copies: no flip, nothing counted");
        lists_met(&FLIGHT, true, false);
        assert_eq!((since(), FLIGHT.slot()), ([1, 0, 0], slot ^ 1), "in place: flipped, a submission that found nothing");
        let writer = FLIGHT.enter();
        lists_met(&FLIGHT, true, false);
        assert_eq!(since(), [2, 1, 0], "found a write in flight, and did not wait for it");
        drop(writer);
        lists_met(&FLIGHT, true, true);
        assert_eq!(since(), [3, 1, 0], "nothing in flight: nothing to wait for");
    }

    /// With the wait, a submission goes after a section of the lock that
    /// was writing in place when it began: it blocks until the section has
    /// ended, and the bytes are whole when it comes back.
    #[test]
    fn with_the_wait_a_submission_goes_after_a_write_in_flight() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static AT: AtomicBool = AtomicBool::new(false);
        static GO: AtomicBool = AtomicBool::new(false);
        static SENT: AtomicBool = AtomicBool::new(false);
        let _counted = counted();
        let title: &'static [u8] = leaked(8192, |i| (i * 7 + 3) as u8);
        let card_memory: &'static mut [u8] = leaked(8192, |_| 0xAA);
        let card_at = card_memory.as_ptr() as usize;
        // SAFETY: the test's own bytes, written under `LOCK` only.
        let card = unsafe { crate::cardwrite::CardBytes::new(card_memory.as_mut_ptr(), 8192) }.expect("a mapping");
        let start = title.as_ptr() as usize;
        let met = MET.each_ref().map(|c| c.load(Ordering::Relaxed));
        let writer = std::thread::spawn(move || {
            let mut feed = Held(LOCK.lock().unwrap());
            feed.inplace = Some(card);
            let mut made: Option<Made> = None;
            assert!(feed.queue(start, start + 100, start + 4196, &mut made).is_ok());
            // The section is still open: more could be written, nothing is fenced.
            stopped(&AT, &GO);
            assert!(feed.queue(start, start + 6000, start + 6016, &mut made).is_ok());
        });
        assert!(until(|| AT.load(Ordering::SeqCst)), "the writer did not write");
        let submission = std::thread::spawn(|| {
            lists_met(&IN_FLIGHT, true, true);
            SENT.store(true, Ordering::SeqCst);
        });
        until(|| IN_FLIGHT.waiters.load(Ordering::SeqCst) == 1 || SENT.load(Ordering::SeqCst));
        assert!(!SENT.load(Ordering::SeqCst), "the submission went on with a section writing in place");
        GO.store(true, Ordering::SeqCst);
        submission.join().expect("the submission");
        // SAFETY: the test's bytes; the writer's section has ended (the submission waited for it).
        let card_now = unsafe { std::slice::from_raw_parts(card_at as *const u8, 8192) };
        assert_eq!(&card_now[100..4196], &title[100..4196]);
        assert_eq!(&card_now[6000..6016], &title[6000..6016], "what the section wrote after the submission began is there too");
        writer.join().expect("the writer");
        let now = MET.each_ref().map(|c| c.load(Ordering::Relaxed));
        assert_eq!([now[0] - met[0], now[1] - met[1]], [1, 1]);
        assert!(now[2] > met[2], "the wait is timed");
        // Without the wait the same submission comes back at once.
        let held = IN_FLIGHT.enter();
        lists_met(&IN_FLIGHT, true, false);
        drop(held);
    }

    /// The wait is in force only where the heap is written in place and it
    /// was asked; the check changes nothing of it (the writes stay under
    /// the lock, and are waited for as without it).
    #[test]
    fn the_wait_is_in_force_only_when_asked_and_in_place() {
        for checking in [false, true] {
            for stage_unlocked in [false, true] {
                let asked = Asked { wait: true, stage_unlocked, ..Asked::default() };
                assert!(mode_of(true, checking, asked).wait);
                assert!(!mode_of(false, checking, asked).wait, "fed by copies: the sends wait, not the submission");
                assert!(!mode_of(true, checking, Asked { wait: false, stage_unlocked, ..Asked::default() }).wait, "not asked");
            }
        }
    }

    /// The first fill reads each switch once, hands them to the one
    /// function that decides, and sets what it decided before the heap's
    /// range is published.
    #[test]
    fn the_first_fill_reads_the_switches_once_and_sets_what_was_decided() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let from = code.find("\npub(crate) fn fill(").expect("fill");
        let fill = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        for switch in ["fed_stage_unlocked", "fed_inplace_wait", "fed_inplace_unlocked", "fed_inplace_helpers", "fed_inplace_avx2", "fed_light_counters"] {
            assert_eq!(code.matches(&format!("crate::perf_flags::{switch}()")).count(), 1, "{switch} is read in one place");
            assert_eq!(fill.matches(&format!("crate::perf_flags::{switch}()")).count(), 1, "{switch}: {fill}");
        }
        assert_eq!(fill.matches("mode_of(in_place, feed.checking(), asked)").count(), 1, "{fill}");
        let range = fill.find("RANGE[1].store(").expect("the range");
        for set in ["STAGE_UNLOCKED.store(mode.stage_unlocked", "IN_PLACE.store(in_place", "WAIT.store(mode.wait", "HELPERS.store(mode.helpers", "WIDE.store(mode.wide", "LIGHT.store(mode.light", "feed.wide = mode.wide"] {
            assert!(fill.find(set).unwrap_or_else(|| panic!("`{set}` in {fill}")) < range, "`{set}` before the range");
        }
        assert_eq!(in_force_of(false, false, false, false, false), Vec::<&str>::new());
        assert_eq!(in_force_of(true, true, false, false, false), ["LEONIDA_FED_STAGE_UNLOCKED", "LEONIDA_FED_INPLACE_WAIT"]);
    }

    /// A mapping over memory of a test's own that outlives its threads,
    /// and where its bytes are.
    fn a_card(len: usize) -> (&'static crate::cardwrite::CardBytes, &'static [u8]) {
        let memory = leaked(len, |_| 0xAA);
        // SAFETY: the test's own bytes, written through the mapping alone.
        let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), len) }.expect("a mapping");
        (Box::leak(Box::new(card)), memory)
    }

    /// The feed's counts and what was written in place, but the times.
    fn counts_now() -> Vec<u64> {
        let mut counts: Vec<u64> = COUNTS.iter().map(|c| c.load(Ordering::Relaxed)).collect();
        counts[HELD_NS] = 0;
        counts.extend(WROTE[..4].iter().map(|c| c.load(Ordering::Relaxed)));
        counts
    }

    /// With no lock, an announcement lands the same bytes and counts the
    /// same as under it: the pieces outside the card's own ranges, the
    /// rest refused once (the other port's case of a range under the
    /// card's own memory).
    #[test]
    fn unlocked_writes_land_the_same_bytes_and_counts_as_locked_ones() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let _counted = counted();
        let title: &'static [u8] = leaked(0x4000, |i| (i * 13 + i / 256 + 5) as u8);
        let start = title.as_ptr() as usize;
        let own = vec![(start + 0x100, start + 0x200), (start + 0x800, start + 0x900)];
        let said = [(0, 0x1000, Event::TransientRetired), (0x1800, 0x2000, Event::WriteBack), (0x150, 0x40, Event::Flip), (0x3ff0, 0x100, Event::Material)];
        let (locked, locked_bytes) = a_card(0x4000);
        let (unlocked, unlocked_bytes) = a_card(0x4000);
        // Under the lock.
        {
            let mut feed = LOCK.lock().unwrap();
            feed.inplace = Some(locked.clone());
            feed.cards_own = own.clone();
        }
        let into = Into { lock: &LOCK, flight: &FLIGHT, unlocked: false, noted: None, staged: &STAGED };
        let before = counts_now();
        for (at, len, event) in said {
            written_into(&into, |_| Some((start, start + 0x4000)), no_make, start + at, len, event);
        }
        let under: Vec<u64> = counts_now().iter().zip(&before).map(|(n, b)| n - b).collect();
        // With no lock.
        let before = counts_now();
        for (at, len, event) in said {
            let (from, to) = (start + at, (start + at + len).min(start + 0x4000));
            write_unlocked(unlocked, FLIGHT.enter(), None, None, false, &own, start, from, to, event);
        }
        let without: Vec<u64> = counts_now().iter().zip(&before).map(|(n, b)| n - b).collect();
        assert_eq!(without, under, "the same counts");
        assert!(unlocked_bytes == locked_bytes, "the same bytes on the card");
        assert_eq!(&unlocked_bytes[..0x100], &title[..0x100]);
        assert!(unlocked_bytes[0x100..0x200].iter().all(|&b| b == 0xAA), "the card's own bytes are not written");
        assert_eq!(&unlocked_bytes[0x200..0x800], &title[0x200..0x800]);
        assert_eq!(&unlocked_bytes[0x900..0x1000], &title[0x900..0x1000]);
        let e = 2 * Event::TransientRetired as usize;
        assert_eq!((without[e], without[e + 1]), (3, 0x100 + 0x600 + 0x700), "three pieces of the first range");
        assert_eq!((without[REFUSED], without[REFUSED + 1]), (2, 0x200 + 0x40), "refused once a range, with the bytes passed over");
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    /// Eight threads write ranges apart at once with no lock: every byte
    /// lands, and none is left in flight.
    #[test]
    fn eight_threads_writing_apart_ranges_at_once_land_every_byte() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        const EACH: usize = 300;
        const PIECE: usize = 2048;
        let _counted = counted();
        let title: &'static [u8] = leaked(8 * EACH * PIECE, |i| (i * 31 + i / 977 + 7) as u8);
        let (card, bytes) = a_card(title.len());
        let start = title.as_ptr() as usize;
        let go = Arc::new(std::sync::Barrier::new(8));
        let writers: Vec<_> = (0..8)
            .map(|t| {
                let go = go.clone();
                std::thread::spawn(move || {
                    go.wait();
                    for i in 0..EACH {
                        let from = start + (t * EACH + i) * PIECE;
                        write_unlocked(card, FLIGHT.enter(), None, None, false, &[], start, from, from + PIECE, Event::WriteBack);
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().expect("a writer");
        }
        assert!(bytes == title, "every byte landed");
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    /// An unlocked write runs its store fence before it leaves the count,
    /// once for a call that wrote and not for one wholly refused.
    #[test]
    fn an_unlocked_write_is_fenced_before_it_leaves_the_count() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let _counted = counted();
        let title: &'static [u8] = leaked(8192, |i| i as u8);
        let (card, _) = a_card(8192);
        let start = title.as_ptr() as usize;
        let fences = crate::cardwrite::FENCES.get();
        write_unlocked(card, FLIGHT.enter(), None, None, false, &[], start, start + 100, start + 5000, Event::WriteBack);
        assert_eq!(crate::cardwrite::FENCES.get(), fences + 1, "one fence for a call that wrote");
        write_unlocked(card, FLIGHT.enter(), None, None, false, &[(start, start + 8192)], start, start + 100, start + 5000, Event::WriteBack);
        assert_eq!(crate::cardwrite::FENCES.get(), fences + 1, "none for a call wholly refused");
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let from = code.find("\nfn write_unlocked(").expect("the unlocked write");
        let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        let at = |what: &str| body.find(what).unwrap_or_else(|| panic!("`{what}` in {body}"));
        assert!(at("card.write_known(") < at("crate::cardwrite::fence();"), "{body}");
        assert!(at("crate::cardwrite::fence();") < at("drop(guard);"), "the fence, then out of the count: {body}");
        assert!(at("drop(guard);") < at("WROTE.iter()"), "the counts after: {body}");
        // An announcement enters the count before it reads the card's own ranges.
        let from = code.find("\npub fn written(").expect("written");
        let written = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        let at = |what: &str| written.find(what).unwrap_or_else(|| panic!("`{what}` in {written}"));
        assert!(at("if stop != 0 && (address >= stop || end <= start) {") < at("UNLOCKED.get()"), "outside the heap: nothing, before anything");
        assert!(at("UNLOCKED.get()") < at("IN_FLIGHT.enter()"));
        assert!(at("IN_FLIGHT.enter()") < at("with_cards_own_here("), "{written}");
        assert!(at("with_cards_own_here(") < at("STAGE_UNLOCKED.load("), "before the lock's path");
    }

    /// A submission waits for an unlocked write that began before it,
    /// until that write has fenced.
    #[test]
    fn a_submission_waits_for_an_unlocked_write_that_began_before_it() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static AT: AtomicBool = AtomicBool::new(false);
        static GO: AtomicBool = AtomicBool::new(false);
        static SENT: AtomicBool = AtomicBool::new(false);
        let _counted = counted();
        let title: &'static [u8] = leaked(8192, |i| (i * 3 + 1) as u8);
        let (card, bytes) = a_card(8192);
        let start = title.as_ptr() as usize;
        let writer = std::thread::spawn(move || {
            BEFORE_FENCE.set(Some(|| stopped(&AT, &GO)));
            write_unlocked(card, FLIGHT.enter(), None, None, false, &[], start, start, start + 8192, Event::WriteBack);
        });
        assert!(until(|| AT.load(Ordering::SeqCst)), "the writer did not write");
        let submission = std::thread::spawn(|| {
            lists_met(&FLIGHT, true, true);
            SENT.store(true, Ordering::SeqCst);
        });
        until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || SENT.load(Ordering::SeqCst));
        assert!(!SENT.load(Ordering::SeqCst), "the submission went on with a write not yet fenced");
        GO.store(true, Ordering::SeqCst);
        submission.join().expect("the submission");
        assert!(bytes == title);
        writer.join().expect("the writer");
    }

    /// The card's own ranges are read from the thread's own snapshot,
    /// taken anew when they were published again, on any thread.
    #[test]
    fn the_cards_own_ranges_are_read_from_the_threads_snapshot_and_refreshed_on_a_new_generation() {
        let _counted = counted();
        cards_published(&[(10, 20), (30, 40)]);
        assert_eq!(with_cards_own_here(|own| own.to_vec()), [(10, 20), (30, 40)]);
        let generation = CARDS_GEN.load(Ordering::SeqCst);
        let held = CARDS_HERE.with(|here| Arc::as_ptr(&here.borrow().1));
        assert_eq!(with_cards_own_here(|own| own.to_vec()), [(10, 20), (30, 40)]);
        assert_eq!(CARDS_HERE.with(|here| Arc::as_ptr(&here.borrow().1)), held, "the same snapshot while nothing changed");
        assert_eq!(std::thread::spawn(|| with_cards_own_here(|own| own.to_vec())).join().expect("a thread"), [(10, 20), (30, 40)]);
        cards_published(&[(50, 60)]);
        assert_eq!(CARDS_GEN.load(Ordering::SeqCst), generation + 1);
        assert_eq!(with_cards_own_here(|own| own.to_vec()), [(50, 60)], "refreshed");
        cards_published(&[]);
        assert!(with_cards_own_here(|own| own.is_empty()));
    }

    /// A change of the card's own ranges returns only when no write
    /// planned with the old ranges is in flight: a writer that entered
    /// before it is waited for, and the next one reads the new ranges.
    #[test]
    fn cards_own_returns_only_when_no_write_planned_with_the_old_ranges_is_in_flight() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static AT: AtomicBool = AtomicBool::new(false);
        static GO: AtomicBool = AtomicBool::new(false);
        static CHANGED: AtomicBool = AtomicBool::new(false);
        let _counted = counted();
        let title: &'static [u8] = leaked(8192, |i| (i * 3 + 1) as u8);
        let (card, bytes) = a_card(8192);
        let start = title.as_ptr() as usize;
        cards_published(&[]);
        let writer = std::thread::spawn(move || {
            BEFORE_FENCE.set(Some(|| stopped(&AT, &GO)));
            let guard = FLIGHT.enter();
            with_cards_own_here(|own| write_unlocked(card, guard, None, None, false, own, start, start, start + 4096, Event::WriteBack));
        });
        assert!(until(|| AT.load(Ordering::SeqCst)), "the writer did not write");
        let change = std::thread::spawn(move || {
            cards_own_into(&LOCK, &FLIGHT, || true, vec![(start, start + 4096)]);
            CHANGED.store(true, Ordering::SeqCst);
        });
        until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || CHANGED.load(Ordering::SeqCst));
        assert!(!CHANGED.load(Ordering::SeqCst), "the change came back with a write of the old ranges in flight");
        assert_eq!(LOCK.lock().unwrap().cards_own, [(start, start + 4096)], "the feed's own are set meanwhile");
        GO.store(true, Ordering::SeqCst);
        change.join().expect("the change");
        writer.join().expect("the writer");
        assert_eq!(&bytes[..4096], &title[..4096], "the write planned before the change landed");
        // A writer from now on reads the new ranges: nothing of the card's own is written.
        let (after, after_bytes) = a_card(8192);
        let guard = FLIGHT.enter();
        with_cards_own_here(|own| write_unlocked(after, guard, None, None, false, own, start, start, start + 8192, Event::WriteBack));
        assert!(after_bytes[..4096].iter().all(|&b| b == 0xAA));
        assert_eq!(&after_bytes[4096..], &title[4096..]);
        // Under the lock's path the change waits for nobody.
        let held = FLIGHT.enter();
        cards_own_into(&LOCK, &FLIGHT, || false, Vec::new());
        drop(held);
        cards_published(&[]);
    }

    /// A flip's ranges left to a thread: the flip goes on at once, a
    /// submission's lists wait until all of them have landed, and what landed
    /// is what the flip told of, the card's own left out.
    #[test]
    fn the_flips_ranges_written_beside_are_there_before_the_lists() {
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static AT: AtomicBool = AtomicBool::new(false);
        static GO: AtomicBool = AtomicBool::new(false);
        static MET_IT: AtomicBool = AtomicBool::new(false);
        let _counted = counted();
        let title: &'static [u8] = leaked(3 * 8192, |i| (i * 7 + i / 256 + 1) as u8);
        let (card, bytes) = a_card(3 * 8192);
        let start = title.as_ptr() as usize;
        let own = [(start + 9000, start + 9100)];
        let (writer, work) = std::sync::mpsc::channel::<Work>();
        let serving = std::thread::spawn(move || work.into_iter().for_each(|work| work()));
        let ranges = [(start + 100, start + 8000), (start + 8192, start + 16000), (start + 20000, start + 20001)];
        leave_to(&writer, &FLIGHT, ranges.into_iter(), move |guard, from, to| {
            stopped(&AT, &GO);
            write_unlocked(card, guard, None, None, false, &own, start, from, to, Event::Flip);
        });
        // (The flip is back here, with nothing written.)
        assert!(until(|| AT.load(Ordering::SeqCst)));
        assert!(bytes.iter().all(|&b| b == 0xAA));
        let lists = std::thread::spawn(|| {
            lists_met(&FLIGHT, true, true);
            MET_IT.store(true, Ordering::SeqCst);
        });
        assert!(until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1), "the lists wait");
        assert!(!MET_IT.load(Ordering::SeqCst));
        GO.store(true, Ordering::SeqCst);
        lists.join().unwrap();
        let landed = |i: usize| ranges.iter().any(|&(a, b)| (a..b).contains(&(start + i))) && !(own[0].0..own[0].1).contains(&(start + i));
        for (i, &byte) in bytes.iter().enumerate() {
            assert_eq!(byte, if landed(i) { title[i] } else { 0xAA }, "byte {i}");
        }
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
        // With its thread gone the flip writes them itself.
        drop(writer);
        serving.join().unwrap();
        let (gone, _) = std::sync::mpsc::channel::<Work>();
        static HERE: AtomicUsize = AtomicUsize::new(0);
        leave_to(&gone, &FLIGHT, [(1, 2), (3, 4)].into_iter(), |guard, _, _| {
            drop(guard);
            HERE.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(HERE.load(Ordering::SeqCst), 2);
        assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
    }

    /// The ranges told again as they are: the flip goes on with a write in
    /// flight, publishes nothing, and writers go on by the same ranges. Other
    /// ranges still wait for it, and so do the same ones as it was before.
    #[test]
    fn the_same_ranges_told_again_wait_for_nobody() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        static DONE: AtomicUsize = AtomicUsize::new(0);
        let _counted = counted();
        SAME_CARDS_PASS.set(Some(true));
        let own = vec![(64, 128), (256, 512)];
        cards_own_into(&LOCK, &FLIGHT, || true, own.clone());
        let (generation, epoch) = (CARDS_GEN.load(Ordering::SeqCst), FLIGHT.epoch.load(Ordering::SeqCst));
        let writing = FLIGHT.enter();
        for _ in 0..3 {
            cards_own_into(&LOCK, &FLIGHT, || true, own.clone());
        }
        assert_eq!(CARDS_GEN.load(Ordering::SeqCst), generation, "nothing published");
        assert_eq!(FLIGHT.epoch.load(Ordering::SeqCst), epoch, "nothing waited for");
        assert_eq!(with_cards_own_here(|own| own.to_vec()), own);
        // Another range, then the same one as before the switch: each on a
        // thread of its own, which the write in flight holds.
        let changed = own.clone();
        let waits = |same: bool, ranges: Vec<(usize, usize)>| {
            std::thread::spawn(move || {
                SAME_CARDS_PASS.set(Some(same));
                cards_own_into(&LOCK, &FLIGHT, || true, ranges);
                DONE.fetch_add(1, Ordering::SeqCst);
            })
        };
        let first = waits(true, vec![(64, 128)]);
        assert!(until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1), "a change waits");
        assert_eq!((DONE.load(Ordering::SeqCst), LOCK.lock().unwrap().cards_own.clone()), (0, vec![(64, 128)]));
        drop(writing);
        first.join().unwrap();
        let writing = FLIGHT.enter();
        let again = waits(false, vec![(64, 128)]);
        assert!(until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1), "off: the same ranges wait too");
        assert_eq!(DONE.load(Ordering::SeqCst), 1);
        drop(writing);
        again.join().unwrap();
        assert_ne!(with_cards_own_here(|own| own.to_vec()), changed);
        cards_published(&[]);
        SAME_CARDS_PASS.set(None);
    }

    /// Writes leave the lock only where the heap is written in place, it
    /// was asked and the check keeps no model; they bring the wait with
    /// them.
    #[test]
    fn the_unlocked_path_is_off_with_the_check_and_on_copies_and_forces_the_wait() {
        let asked = Asked { unlocked: true, ..Asked::default() };
        let mode = |stage_unlocked, wait, unlocked| Mode { stage_unlocked, wait, unlocked, helpers: false, wide: false, light: false };
        assert_eq!(mode_of(true, false, asked), mode(false, true, true), "asked, in place, unchecked");
        assert_eq!(mode_of(true, true, asked), mode(false, false, false), "with the check: under the lock");
        assert_eq!(mode_of(false, false, asked), mode(false, false, false), "fed by copies");
        let both = Asked { unlocked: true, wait: true, stage_unlocked: true, ..Asked::default() };
        assert_eq!(mode_of(true, true, both), mode(false, true, false), "the wait asked for itself stays");
        assert_eq!(mode_of(false, false, both), mode(true, false, false));
        assert!(!mode_of(true, false, Asked::default()).unlocked, "not asked");
        assert_eq!(in_force_of(false, true, true, false, false), ["LEONIDA_FED_INPLACE_WAIT", "LEONIDA_FED_INPLACE_UNLOCKED"]);
    }

    /// The handle the unlocked writers use is set in the first fill alone,
    /// from the feed's own mapping, with the card's own ranges published
    /// first, all before the heap's range.
    #[test]
    fn the_unlocked_handle_is_set_in_fill_alone_from_the_feeds_own_mapping() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        assert_eq!(code.matches("UNLOCKED.set(").count(), 1, "set in one place");
        let from = code.find("\npub(crate) fn fill(").expect("fill");
        let fill = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        let at = |what: &str| fill.find(what).unwrap_or_else(|| panic!("`{what}` in {fill}"));
        assert!(at("if mode.unlocked") < at("cards_published(&feed.cards_own);"));
        assert!(at("cards_published(&feed.cards_own);") < at("UNLOCKED.set(card.clone())"), "the ranges before the handle");
        assert!(at("UNLOCKED.set(card.clone())") < at("RANGE[1].store("), "the handle before the range");
        assert!(fill.contains("&& let Some(card) = &feed.inplace"), "from the feed's own mapping: {fill}");
        assert_eq!(code.matches("FirstFill(())").count(), 2, "the fed copy's mapping still goes to the first fill alone");
    }

    mod batch_tests {
        use super::*;
        use std::time::Duration;

        const PAGE: usize = 4096;

        static BUDGETS: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());

        fn readable(src: usize, len: usize) -> bool {
            let mut budgets = BUDGETS.lock().unwrap_or_else(|e| e.into_inner());
            for page in src / PAGE..=(src + len - 1) / PAGE {
                if let Some(b) = budgets.iter_mut().find(|b| b.0 == page && b.1 > 0) {
                    b.1 -= 1;
                    return false;
                }
            }
            true
        }

        /// A copier whose source pages fail as [`BUDGETS`] says: zeros go in.
        fn oracle(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> crate::cardwrite::Wrote {
            if readable(src, len) {
                return in_place_copy(card, at, src, len);
            }
            assert!(card.zero(at, len));
            crate::cardwrite::Wrote::Zeros
        }

        fn noise(len: usize, seed: u64) -> Vec<u8> {
            let mut x = seed | 1;
            (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as u8
                })
                .collect()
        }

        /// The serial path's writes and counts, piece by piece, as
        /// [`write_unlocked`] makes them.
        fn serial_direct(
            ranges: &[(usize, usize, Event)],
            (start, stop): (usize, usize),
            card: &crate::cardwrite::CardBytes,
            own: &[(usize, usize)],
            copy: fastcopy::Copier,
            tally: &mut Vec<(usize, u64)>,
        ) {
            use crate::cardwrite::Wrote;
            for &(address, len, event) in ranges {
                if len == 0 {
                    continue;
                }
                let end = address.saturating_add(len);
                if address >= stop || end <= start {
                    continue;
                }
                let (from, to) = (address.max(start), end.min(stop));
                let mut kept = 0usize;
                for (a, b) in outside(from, to, own) {
                    match copy(card, a - start, a, b - a) {
                        Wrote::Outside => tally.push((WROTE_AT + 2, 1)),
                        how => {
                            if how != Wrote::Whole {
                                tally.push((FAULTED, 1));
                            }
                            tally.push((WROTE_AT, 1));
                            tally.push((WROTE_AT + 1, (b - a) as u64));
                        }
                    }
                    kept += b - a;
                    tally.push((2 * event as usize, 1));
                    tally.push((2 * event as usize + 1, (b - a) as u64));
                }
                if kept < to - from {
                    tally.push((REFUSED, 1));
                    tally.push((REFUSED + 1, (to - from - kept) as u64));
                }
            }
        }

        struct Case {
            title: Vec<u8>,
            own: Vec<(usize, usize)>,
            ranges: Vec<(usize, usize, Event)>,
        }

        fn case(seed: u64) -> Case {
            let title = noise(3 << 20, seed);
            let start = title.as_ptr() as usize;
            let stop = start + title.len();
            let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = |most: usize| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x as usize) % most
            };
            let mut own = Vec::new();
            let mut at = start + next(1 << 16);
            while at < stop - (1 << 16) {
                let len = PAGE + next(40_000);
                own.push((at, (at + len).min(stop)));
                at += len + 1 + next(400_000);
            }
            let events = [Event::TransientRelease, Event::TransientRetired, Event::WriteBack];
            let mut ranges = Vec::new();
            let mut at = start - 100;
            while at < stop - 300_000 {
                let len = 1 + next(300_000);
                ranges.push((at, len, events[ranges.len() % 3]));
                at += len + PAGE + next(50_000);
            }
            ranges.push((at, 200_000, Event::TransientRelease));
            ranges.push((start - 8192, 4096, Event::TransientRetired));
            ranges.push((stop + 300_000, 4096, Event::TransientRetired));
            ranges.push((start + 77, 0, Event::TransientRelease));
            for i in (1..ranges.len()).rev() {
                ranges.swap(i, next(i + 1));
            }
            Case { title, own, ranges }
        }

        fn heap_of(c: &Case) -> (usize, usize) {
            let start = c.title.as_ptr() as usize;
            (start, start + c.title.len())
        }

        /// A card of the case's size, every byte 0x5a.
        fn card_of(c: &Case) -> (&'static crate::cardwrite::CardBytes, &'static [u8]) {
            let memory: &'static mut [u8] = vec![0x5au8; c.title.len()].leak();
            // SAFETY: the test's own bytes, written through the mapping alone.
            let card = unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping");
            (Box::leak(Box::new(card)), memory)
        }

        type Landing = (&'static [u8], Vec<(usize, u64)>, bool, Option<bool>);

        fn shared_land(c: &Case, pool: &'static fastcopy::Pool, copy: fastcopy::Copier) -> Landing {
            let (card, bytes) = card_of(c);
            let mut plan = Plan::default();
            let met = direct_plan(&c.ranges, heap_of(c), &c.own, &mut plan);
            let mut tally = Vec::new();
            let shared = land(&plan, card, 0, pool, copy, |at, n| tally.push((at, n)));
            (bytes, tally, met, shared)
        }

        fn serial_land(c: &Case, copy: fastcopy::Copier) -> (&'static [u8], Vec<(usize, u64)>) {
            let (card, bytes) = card_of(c);
            let mut tally = Vec::new();
            serial_direct(&c.ranges, heap_of(c), card, &c.own, copy, &mut tally);
            (bytes, tally)
        }

        fn leaked_pool(helpers: usize) -> &'static fastcopy::Pool {
            Box::leak(Box::new(fastcopy::Pool::new(helpers, Duration::from_micros(50))))
        }

        fn plan_of(c: &Case) -> Plan {
            let mut plan = Plan::default();
            direct_plan(&c.ranges, heap_of(c), &c.own, &mut plan);
            plan
        }

        #[test]
        fn shared_landing_matches_the_serial_fast_path_byte_for_byte_and_count_for_count() {
            for helpers in [0, 1, 3] {
                let pool = leaked_pool(helpers);
                for seed in 1..5u64 {
                    let c = case(seed);
                    assert!(!fastcopy::overlapping(&plan_of(&c).pieces));
                    let (want, want_tally) = serial_land(&c, in_place_copy);
                    let (got, got_tally, met, shared) = shared_land(&c, pool, in_place_copy);
                    assert!(met);
                    assert_eq!(shared.is_some(), helpers > 0, "helpers {helpers} seed {seed}");
                    assert!(want == got, "helpers {helpers} seed {seed}: card bytes differ");
                    assert_eq!(want_tally, got_tally, "helpers {helpers} seed {seed}: counts differ");
                }
            }
        }

        #[test]
        fn shared_landing_through_the_fault_safe_copier_matches_the_serial_one() {
            let pool = leaked_pool(2);
            for seed in 7..9u64 {
                let c = case(seed);
                let (want, want_tally) = serial_land(&c, in_place_copy);
                let (got, got_tally, _, shared) = shared_land(&c, pool, in_place_copy);
                assert!(shared.is_some());
                assert!(want == got, "seed {seed}: card bytes differ");
                assert_eq!(want_tally, got_tally);
                assert!(got != vec![0x5au8; got.len()].as_slice() && want_tally.iter().all(|t| t.0 != FAULTED));
            }
        }

        fn with_budgets<R>(budgets: &[(usize, u32)], f: impl FnOnce() -> R) -> R {
            *BUDGETS.lock().unwrap_or_else(|e| e.into_inner()) = budgets.to_vec();
            let r = f();
            BUDGETS.lock().unwrap_or_else(|e| e.into_inner()).clear();
            r
        }

        /// (The other port tries a faulted piece twice, in place and
        /// then by a fallback; here the one write falls back inside
        /// itself, `CardBytes::write_known`, so a piece gets one attempt.)
        #[test]
        fn a_faulted_piece_gets_one_attempt_counted_once_in_the_plans_order() {
            static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
            let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            let c = case(21);
            let plan = plan_of(&c);
            let mut big = plan.pieces.iter().filter(|p| p.len > 8 * PAGE).map(|p| p.src);
            let (one, two, three) = (big.next().unwrap(), big.next().unwrap(), big.next().unwrap());
            let page = |a: usize| a / PAGE;
            let scenarios: [&[(usize, u32)]; 3] = [
                &[(page(one + 2 * PAGE), 1)],
                &[(page(one + 2 * PAGE), u32::MAX)],
                &[(page(one + 2 * PAGE), 1), (page(two), 1), (page(three + PAGE), 1)],
            ];
            let (clean, clean_tally) = serial_land(&c, in_place_copy);
            for helpers in [0, 2] {
                let pool = leaked_pool(helpers);
                for (k, budgets) in scenarios.iter().enumerate() {
                    let (want, want_tally) = with_budgets(budgets, || serial_land(&c, oracle));
                    let (got, got_tally, _, shared) = with_budgets(budgets, || shared_land(&c, pool, oracle));
                    let faults = want_tally.iter().filter(|t| t.0 == FAULTED).count();
                    assert_eq!(faults, budgets.len(), "scenario {k}: each faulted piece is counted once");
                    assert!(want != clean && want_tally.len() == clean_tally.len() + faults, "scenario {k}: zeros went in for it");
                    assert_eq!(shared.is_some(), helpers > 0);
                    assert!(want == got, "helpers {helpers} scenario {k}: card bytes differ");
                    assert_eq!(want_tally, got_tally, "helpers {helpers} scenario {k}: counts differ");
                }
            }
            let mut doubled = case(22);
            let first = (doubled.title.as_ptr() as usize + 0x10_0000, 16 * PAGE, Event::TransientRetired);
            doubled.ranges = vec![first, (first.0 + PAGE, PAGE, Event::TransientRetired), first];
            doubled.own.clear();
            let budgets = [(page(first.0 + PAGE), 2)];
            let pool = leaked_pool(2);
            let (want, want_tally) = with_budgets(&budgets, || serial_land(&doubled, oracle));
            let (got, got_tally, _, shared) = with_budgets(&budgets, || shared_land(&doubled, pool, oracle));
            assert!(shared.is_none(), "a batch writing one byte twice is not shared");
            assert!(want == got && want_tally == got_tally);
        }

        #[test]
        fn only_two_or_more_pieces_apart_in_card_and_title_pages_reaching_min_are_shareable() {
            let at = |o: usize, len: usize| fastcopy::Piece { src: 0x10_0000 + o, at: 0x90_0000 + o, len };
            assert!(!shareable(&[], 0));
            assert!(!shareable(&[at(0, 1 << 20)], 0));
            assert!(shareable(&[at(0, 300), at(PAGE, 700)], 1000));
            assert!(!shareable(&[at(0, 300), at(PAGE, 700)], 1001));
            assert!(!shareable(&[at(0, 300), at(300, 700)], 0));
            let far = fastcopy::Piece { src: 0x20_0000, at: 0x90_0000 + 299, len: 10 };
            assert!(!shareable(&[at(0, 300), far], 0));
            assert!(shareable(&[at(0, 299), far], 0));
        }

        #[test]
        fn a_batch_not_shared_goes_range_by_range_in_order_and_a_shared_one_not_again() {
            let ranges = [(0x1000, 0x400, Event::TransientRelease), (0x9000, 0, Event::TransientRetired), (0x1000, 0x400, Event::TransientRetired)];
            let mut sent = Vec::new();
            assert!(!routed(&ranges, |_| false, |a, n, e| sent.push((a, n, e))));
            assert_eq!(sent, ranges.to_vec());
            let mut offered = Vec::new();
            sent.clear();
            assert!(routed(
                &ranges,
                |r| {
                    offered.extend_from_slice(r);
                    true
                },
                |a, n, e| sent.push((a, n, e))
            ));
            assert_eq!(offered, ranges.to_vec());
            assert!(sent.is_empty());
        }

        #[test]
        fn only_a_direct_unchecked_batch_of_at_least_min_bytes_is_shared() {
            assert!(shares(0x2000, true, false, 1000, 1000));
            assert!(shares(0x2000, true, false, 1001, 1000));
            assert!(!shares(0x2000, true, false, 999, 1000));
            assert!(!shares(0, true, false, 1 << 30, 1000));
            assert!(!shares(0x2000, false, false, 1 << 30, 1000));
            assert!(!shares(0x2000, true, true, 1 << 30, 1000));
            assert_eq!(batch_bytes(&[(0, usize::MAX, Event::Layer), (0, 5, Event::Layer)]), usize::MAX);
            assert_eq!(batch_bytes(&[(0, 7, Event::Layer), (0, 5, Event::Layer)]), 12);
        }

        #[test]
        fn ranges_wholly_outside_the_heap_meet_nothing_and_copy_nothing() {
            let title = noise(1 << 16, 3);
            let start = title.as_ptr() as usize;
            let stop = start + title.len();
            let ranges = [(start - 4096, 4096, Event::TransientRetired), (stop, 1 << 20, Event::TransientRelease), (start + 64, 0, Event::TransientRelease)];
            let mut plan = Plan::default();
            assert!(!direct_plan(&ranges, (start, stop), &[], &mut plan));
            assert!(plan.pieces.is_empty() && plan.steps.is_empty());
        }

        #[test]
        fn a_range_under_the_cards_own_memory_is_refused_there_and_counted() {
            let start = 0x100_0000usize;
            let stop = start + 0x10_0000;
            let own = [(start + 0x100, start + 0x200), (start + 0x800, start + 0x900)];
            let mut plan = Plan::default();
            assert!(direct_plan(&[(start, 0x1000, Event::TransientRetired)], (start, stop), &own, &mut plan));
            assert_eq!(
                plan.pieces,
                vec![
                    fastcopy::Piece { src: start, at: 0, len: 0x100 },
                    fastcopy::Piece { src: start + 0x200, at: 0x200, len: 0x600 },
                    fastcopy::Piece { src: start + 0x900, at: 0x900, len: 0x700 },
                ]
            );
            let e = 2 * Event::TransientRetired as usize;
            let (c, n) = (Step::Copy, Step::Count);
            assert_eq!(
                plan.steps,
                vec![c(0), n(e, 1), n(e + 1, 0x100), c(1), n(e, 1), n(e + 1, 0x600), c(2), n(e, 1), n(e + 1, 0x700), n(REFUSED, 1), n(REFUSED + 1, 0x200)]
            );
        }

        /// A batch under the least bytes, or of one piece, is written by
        /// its own thread, every byte of it.
        #[test]
        fn a_batch_under_256_kib_or_of_one_piece_is_written_by_its_own_thread() {
            assert_eq!(fastcopy::MIN_BYTES, 256 << 10);
            let pool = leaked_pool(2);
            let title: &'static [u8] = noise(1 << 20, 5).leak();
            let start = title.as_ptr() as usize;
            let heap = (start, start + title.len());
            for ranges in [
                vec![(start, 100_000, Event::TransientRelease), (start + (200 << 10), 100_000, Event::TransientRelease)],
                vec![(start, 1 << 20, Event::TransientRelease)],
            ] {
                let memory: &'static mut [u8] = vec![0x5au8; title.len()].leak();
                // SAFETY: the test's own bytes, written through the mapping alone.
                let card: &'static crate::cardwrite::CardBytes =
                    Box::leak(Box::new(unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping")));
                let mut plan = Plan::default();
                assert!(direct_plan(&ranges, heap, &[], &mut plan));
                assert_eq!(land(&plan, card, fastcopy::MIN_BYTES, pool, in_place_copy, |_, _| {}), None, "not shared");
                for &(at, len, _) in &ranges {
                    assert!(memory[at - start..at - start + len] == title[at - start..at - start + len]);
                }
            }
        }

        static HELD: AtomicBool = AtomicBool::new(false);
        static RELEASE: AtomicBool = AtomicBool::new(false);

        /// A helper holds its piece until the test lets it go.
        fn helper_held(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> crate::cardwrite::Wrote {
            if std::thread::current().name().is_some_and(|n| n.starts_with("leonida-heapfeed-copy")) {
                HELD.store(true, Ordering::SeqCst);
                while !RELEASE.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
            } else {
                // (For 10 s at most: a batch that was not shared has no helper.)
                until(|| HELD.load(Ordering::SeqCst));
            }
            in_place_copy(card, at, src, len)
        }

        /// The batch is one write in flight, entered by the announcing
        /// thread: a submission that flips after it began waits until the
        /// last helper has written, and the batch has left the count.
        #[test]
        fn a_submission_waits_for_a_shared_batch_until_its_last_helper_has_fenced() {
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            static SETTLED: AtomicBool = AtomicBool::new(false);
            let pool = leaked_pool(2);
            let title: &'static [u8] = noise(1 << 20, 9).leak();
            let start = title.as_ptr() as usize;
            let memory: &'static mut [u8] = vec![0x5au8; title.len()].leak();
            let bytes = memory.as_ptr() as usize;
            // SAFETY: the test's own bytes, written through the mapping alone.
            let card: &'static crate::cardwrite::CardBytes =
                Box::leak(Box::new(unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping")));
            // Fifteen pieces of 60 KiB, each on pages of its own.
            let first = start.next_multiple_of(PAGE);
            let ranges: Vec<(usize, usize, Event)> = (0..15).map(|i| (first + i * (64 << 10), 60 << 10, Event::TransientRelease)).collect();
            let said = ranges.clone();
            let batch = std::thread::spawn(move || batch_into(card, FLIGHT.enter(), pool, 0, &[], (start, start + (1 << 20)), &ranges, helper_held, |_, _| {}));
            assert!(until(|| HELD.load(Ordering::SeqCst)), "no helper took a piece");
            let submission = std::thread::spawn(|| {
                let found = FLIGHT.settle(true);
                SETTLED.store(true, Ordering::SeqCst);
                found
            });
            until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || SETTLED.load(Ordering::SeqCst));
            assert!(!SETTLED.load(Ordering::SeqCst), "the submission went on with a helper still writing");
            RELEASE.store(true, Ordering::SeqCst);
            assert!(submission.join().expect("the submission").0);
            // SAFETY: the test's bytes; the batch has left the count, so every writer is done.
            let landed = unsafe { std::slice::from_raw_parts(bytes as *const u8, 1 << 20) };
            for &(at, len, _) in &said {
                assert!(landed[at - start..at - start + len] == title[at - start..at - start + len], "every piece landed before the submission came back");
            }
            let (shared, written) = batch.join().expect("the batch");
            assert_eq!((shared, written), (Some(true), 15 * (60 << 10)));
        }

        /// The batch leaves the count after it landed and after the
        /// announcing thread's own fence.
        #[test]
        fn the_batch_leaves_the_count_after_it_landed() {
            let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
            let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
            let body = |name: &str| {
                let from = code.find(name).unwrap_or_else(|| panic!("{name}"));
                &code[from..from + code[from..].find("\n}\n").expect("its end")]
            };
            let batch = body("\nfn batch_into(");
            let at = |what: &str| batch.find(what).unwrap_or_else(|| panic!("`{what}` in {batch}"));
            assert!(at("land(&plan") < at("crate::cardwrite::fence();") && at("crate::cardwrite::fence();") < at("drop(guard);"), "{batch}");
            let all = body("\nfn written_direct_all(");
            let at = |what: &str| all.find(what).unwrap_or_else(|| panic!("`{what}` in {all}"));
            assert!(at("IN_FLIGHT.enter()") < at("with_cards_own_here("), "entered before the card's own ranges are read: {all}");
            assert!(all.contains("UNLOCKED.get()") && all.contains("fastcopy::shared()"), "{all}");
        }

        /// The helpers bring the unlocked writes and the wait with them,
        /// and are off with the check and on copies.
        #[test]
        fn helpers_force_unlocked_and_the_wait() {
            let asked = Asked { helpers: true, ..Asked::default() };
            assert_eq!(mode_of(true, false, asked), Mode { stage_unlocked: false, wait: true, unlocked: true, helpers: true, wide: false, light: false });
            assert_eq!(mode_of(true, true, asked), Mode { stage_unlocked: false, wait: false, unlocked: false, helpers: false, wide: false, light: false }, "with the check");
            assert_eq!(mode_of(false, false, asked), Mode { stage_unlocked: false, wait: false, unlocked: false, helpers: false, wide: false, light: false }, "fed by copies");
            assert!(!mode_of(true, false, Asked { unlocked: true, ..Asked::default() }).helpers, "not asked");
            assert_eq!(in_force_of(false, true, true, true, false), ["LEONIDA_FED_INPLACE_WAIT", "LEONIDA_FED_INPLACE_UNLOCKED", "LEONIDA_FED_INPLACE_HELPERS"]);
        }
    }

    /// The wide copy is in force only where the heap is written in place,
    /// it was asked and the processor has AVX2; the check changes nothing
    /// of it. In force, each of the three writers uses it: a section of
    /// the lock, an unlocked write, a batch's copier.
    #[test]
    fn the_wide_copy_is_used_only_when_asked_in_place_and_with_avx2() {
        let asked = |avx2, has_avx2| Asked { avx2, has_avx2, ..Asked::default() };
        for checking in [false, true] {
            assert!(mode_of(true, checking, asked(true, true)).wide);
            assert!(!mode_of(true, checking, asked(true, false)).wide, "no AVX2: the switch does nothing");
            assert!(!mode_of(true, checking, asked(false, true)).wide, "not asked");
            assert!(!mode_of(false, checking, asked(true, true)).wide, "fed by copies");
        }
        assert_eq!(in_force_of(false, false, false, false, true), ["LEONIDA_FED_INPLACE_AVX2"]);
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        static FLIGHT: WritesInFlight = WritesInFlight::new();
        let _counted = counted();
        let wide_copies = || crate::safecopy::WIDE_COPIES.get();
        let title: &'static [u8] = leaked(8192, |i| (i * 7 + 3) as u8);
        let start = title.as_ptr() as usize;
        let mut made: Option<Made> = None;
        for wide in [false, true] {
            let before = wide_copies();
            let (card, bytes) = a_card(8192);
            let mut feed = Feed::empty();
            feed.inplace = Some(card.clone());
            feed.wide = wide;
            assert!(feed.queue(start, start + 100, start + 4196, &mut made).is_ok());
            assert_eq!(wide_copies() - before, u64::from(wide), "a section of the lock, wide {wide}");
            write_unlocked(card, FLIGHT.enter(), None, None, wide, &[], start, start + 5000, start + 8192, Event::WriteBack);
            assert_eq!(wide_copies() - before, 2 * u64::from(wide), "an unlocked write, wide {wide}");
            assert_eq!(copier_of(wide, false)(card, 4300, start + 4300, 600), crate::cardwrite::Wrote::Whole);
            assert_eq!(wide_copies() - before, 3 * u64::from(wide), "a batch's copier, wide {wide}");
            assert_eq!(&bytes[100..4196], &title[100..4196]);
            assert_eq!(&bytes[4300..4900], &title[4300..4900]);
            assert_eq!(&bytes[5000..], &title[5000..]);
        }
    }

    mod review_tests {
        use super::*;

        fn body<'a>(code: &'a str, name: &str) -> &'a str {
            let from = code.find(name).unwrap_or_else(|| panic!("{name}"));
            &code[from..from + code[from..].find("\n}\n").expect("its end")]
        }

        /// The first fill sets how the heap is written under the feed's
        /// lock, so a change of the card's own ranges asks it under that
        /// lock too: one that waited for the first fill's lock sees what
        /// the fill decided, publishes its ranges and waits.
        #[test]
        fn a_change_of_the_cards_own_ranges_asks_how_the_heap_is_written_under_the_lock() {
            static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            static UNDER: AtomicBool = AtomicBool::new(false);
            let _counted = counted();
            let generation = CARDS_GEN.load(Ordering::SeqCst);
            let asked = || {
                UNDER.store(matches!(LOCK.try_lock(), Err(std::sync::TryLockError::WouldBlock)), Ordering::SeqCst);
                true
            };
            cards_own_into(&LOCK, &FLIGHT, asked, vec![(64, 128)]);
            assert!(UNDER.load(Ordering::SeqCst), "asked before the feed's lock was taken: a first fill that held it is not seen");
            assert_eq!(CARDS_GEN.load(Ordering::SeqCst), generation + 1, "published");
            assert_eq!(with_cards_own_here(|own| own.to_vec()), [(64, 128)]);
            assert_eq!(FLIGHT.epoch.load(Ordering::SeqCst), 1, "and settled, once");
            cards_published(&[]);
        }

        /// A batch's pieces are noted while they are written, each by the
        /// thread that writes it: one that meets a range another writer
        /// holds is counted with `LEONIDA_CARD_TIMES`, as a single
        /// unlocked write is.
        #[test]
        fn a_batchs_pieces_are_noted_while_they_are_written() {
            let _counted = counted();
            let title: &'static [u8] = leaked(8192, |i| (i * 5 + 1) as u8);
            let start = title.as_ptr() as usize;
            // Another writer's line, on a line that is not this thread's.
            let other = (my_inflight_shard() + 1) % IN_FLIGHT_SHARDS;
            NOTED[other].0[0].store(start + 1000, Ordering::SeqCst);
            NOTED[other].0[1].store(start + 1300, Ordering::SeqCst);
            let before = OVERLAP.each_ref().map(|c| c.load(Ordering::Relaxed));
            for wide in [false, std::arch::is_x86_feature_detected!("avx2")] {
                let (card, bytes) = a_card(8192);
                let wide_before = crate::safecopy::WIDE_COPIES.get();
                assert_eq!(copier_of(wide, true)(card, 900, start + 900, 300), crate::cardwrite::Wrote::Whole);
                assert_eq!(crate::safecopy::WIDE_COPIES.get() - wide_before, u64::from(wide), "by the wide copy where that is in force");
                assert_eq!(&bytes[900..1200], &title[900..1200]);
                assert_eq!(copier_of(wide, false)(card, 900, start + 900, 300), crate::cardwrite::Wrote::Whole, "not noted without the card's times");
            }
            let now = OVERLAP.each_ref().map(|c| c.load(Ordering::Relaxed));
            NOTED[other].0[1].store(0, Ordering::SeqCst);
            NOTED[other].0[0].store(0, Ordering::SeqCst);
            assert_eq!([now[0] - before[0], now[1] - before[1]], [2, 400], "each noted copy met the other writer over 200 bytes");
            let mine = &NOTED[my_inflight_shard()];
            assert_eq!((mine.0[0].load(Ordering::SeqCst), mine.0[1].load(Ordering::SeqCst)), (0, 0), "the line is cleared after the piece");
            let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
            let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
            let all = body(code, "\nfn written_direct_all(");
            assert!(all.contains("copier_of(WIDE.load(Ordering::Relaxed), crate::cardzones::times())"), "{all}");
        }

        /// Fed by copies with every switch off, an announcement makes no
        /// list of pieces to write after the lock; with
        /// `LEONIDA_FED_STAGE_UNLOCKED` it makes one a lock section that
        /// reserved something.
        #[test]
        fn an_announcement_written_under_the_lock_makes_no_list_of_later_writes() {
            static LOCKS: [Mutex<Feed>; 2] = [const { Mutex::new(Feed::empty()) }; 2];
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            static TIMED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
            let _counted = counted();
            let title: &'static [u8] = leaked(16384, |i| (i * 3 + 7) as u8);
            let start = title.as_ptr() as usize;
            let span = move |_: &Feed| Some((start, start + 16384));
            for (i, (unlocked, made)) in [(false, 0), (true, 1)].into_iter().enumerate() {
                let _arena = an_arena(&LOCKS[i]);
                let into = Into { lock: &LOCKS[i], flight: &FLIGHT, unlocked, noted: None, staged: &TIMED };
                let before = TAKES_MADE.get();
                written_into(&into, span, no_make, start + 100, 8192, Event::WriteBack);
                // Outside the heap's range: a lock section that takes nothing.
                written_into(&into, span, no_make, start + 20000, 64, Event::WriteBack);
                assert_eq!(TAKES_MADE.get() - before, made, "written after the lock: {unlocked}");
            }
            // The one timed write: its bytes first, then its nanoseconds.
            assert_eq!(TIMED[0].load(Ordering::Relaxed), 8192, "the bytes of the write timed");
        }

        /// A lock section that reserves more than eight pieces writes
        /// every one of them after the lock.
        #[test]
        fn more_than_eight_pieces_of_one_lock_section_are_all_written() {
            static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            let _counted = counted();
            let arena = an_arena(&LOCK);
            let title: &'static [u8] = leaked(8192, |i| (i * 11 + 2) as u8);
            let start = title.as_ptr() as usize;
            // Eleven ranges of the card's own: twelve pieces around them.
            LOCK.lock().unwrap().cards_own = (0..11).map(|i| (start + 300 + 500 * i, start + 400 + 500 * i)).collect();
            let into = Into { lock: &LOCK, flight: &FLIGHT, unlocked: true, noted: None, staged: &STAGED };
            written_into(&into, move |_: &Feed| Some((start, start + 8192)), no_make, start, 6000, Event::Flip);
            let queued = as_queued(&LOCK.lock().unwrap().queued);
            assert_eq!(queued.len(), 12, "{queued:?}");
            for (at, len, _, offset, _) in queued {
                let (at, len, offset) = (at as usize, len as usize, offset as usize);
                assert!(arena[offset..offset + len] == title[at..at + len], "the piece at {at} was not written");
            }
            assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
        }

        /// A flip between an entry's read of the slot and its place in the
        /// count: the entry sees it at its second look, leaves and enters
        /// the slot writes enter now. (Without the second look it would
        /// stay in the slot a submission already left behind.)
        #[test]
        fn an_entry_that_a_flip_crossed_enters_anew() {
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            BETWEEN_LOOKS.set(Some(|flight| {
                flight.flip();
            }));
            let guard = FLIGHT.enter();
            assert!(BETWEEN_LOOKS.take().is_none(), "the flip was made");
            assert_eq!(FLIGHT.slot(), 1);
            assert_eq!(guard.slot, 1, "the entry stayed in the slot the flip left");
            assert!(!FLIGHT.any(0) && FLIGHT.any(1));
            drop(guard);
            assert!(!FLIGHT.any(1));
        }

        /// The counters the switches are judged by, each at its place.
        #[test]
        fn the_counters_of_the_switches_are_at_their_places() {
            // Overlaps: the writes that met another's range, then the bytes.
            static LINES: [Noted; IN_FLIGHT_SHARDS] = [const { Noted([const { AtomicUsize::new(0) }; 2]) }; IN_FLIGHT_SHARDS];
            static MET_HERE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
            let notes = Notes { lines: &LINES, met: &MET_HERE };
            let other = (my_inflight_shard() + 1) % IN_FLIGHT_SHARDS;
            LINES[other].0[0].store(1000, Ordering::SeqCst);
            LINES[other].0[1].store(2000, Ordering::SeqCst);
            let shard = notes.begin(1500, 9000);
            assert_eq!(shard, my_inflight_shard());
            assert_eq!(MET_HERE.each_ref().map(|c| c.load(Ordering::Relaxed)), [1, 500]);
            assert_eq!(LINES[shard].0[1].load(Ordering::SeqCst), 9000);
            notes.end(shard);
            assert_eq!((LINES[shard].0[0].load(Ordering::SeqCst), LINES[shard].0[1].load(Ordering::SeqCst)), (0, 0));
            assert_eq!(notes.begin(5000, 6000), shard, "apart: not counted");
            notes.end(shard);
            assert_eq!(MET_HERE.each_ref().map(|c| c.load(Ordering::Relaxed)), [1, 500]);
            // Batches: shared and their bytes, then alone and theirs.
            static HERE: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
            batched_into(&HERE, true, 700);
            batched_into(&HERE, false, 90);
            batched_into(&HERE, false, 5);
            assert_eq!(HERE.each_ref().map(|c| c.load(Ordering::Relaxed)), [1, 700, 2, 95]);
            // The frame line takes each and clears it, and hands them over in the minute line's order.
            let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
            let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
            let line = body(code, &format!("\npub(crate) fn {}(frames: f64) {{", "line"));
            for (name, counter) in [
                ("wrote", "WROTE"),
                ("waited", "WAITED"),
                ("enqueue", "ENQUEUE"),
                ("met", "MET"),
                ("staged", "STAGED"),
                ("overlap", "OVERLAP"),
                ("batches", "BATCHES"),
            ] {
                let taken = format!("let {name} = {counter}.each_ref().map(|c| c.swap(0, Ordering::Relaxed));");
                assert_eq!(line.matches(&taken).count(), 1, "`{taken}` in {line}");
            }
            assert!(line.contains("std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));"), "{line}");
            assert!(line.contains("fed_minute(fed_counts(&c), wrote, met, waited, enqueue, staged, overlap, batches);"), "{line}");
            assert!(body(code, "\nfn fed_minute(").contains("wrote: [u64; 5],\n    met: [u64; 3],\n    waited: [u64; 4],\n    enqueue: [u64; 2],\n    staged: [u64; 2],\n    overlap: [u64; 2],\n    batches: [u64; 4],"));
        }

        /// The entry points read what the first fill decided, as it was
        /// decided: each switch's static once, never negated, and handed
        /// to the body the other tests hold.
        #[test]
        fn the_entry_points_read_what_the_first_fill_decided() {
            let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
            let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
            for switch in ["STAGE_UNLOCKED", "IN_PLACE", "WAIT", "HELPERS", "WIDE", "LIGHT"] {
                assert!(!code.contains(&format!("!{switch}.load(")), "{switch} is read negated");
            }
            assert!(!code.contains("!helpers_on()") && !code.contains("UNLOCKED.get().is_none()"));
            // An announcement.
            let written = body(code, "\npub fn written(address: usize, len: usize, event: Event) {");
            let at = |what: &str| written.find(what).unwrap_or_else(|| panic!("`{what}` in {written}"));
            assert!(
                at("if stop != 0\n        && let Some(card) = UNLOCKED.get()\n    {\n        let guard = IN_FLIGHT.enter();")
                    < at("let unlocked = STAGE_UNLOCKED.load(Ordering::Relaxed);"),
                "the unlocked write first"
            );
            at("let wide = WIDE.load(Ordering::Relaxed);");
            // Pins the announcement's light counts as the first fill decided them (M13); exact text, so a reflow breaks it on purpose.
            at("let light = LIGHT.load(Ordering::Relaxed).then_some(&LIGHT_COUNTS);");
            at("with_cards_own_here(|own| write_unlocked(card, guard, noted, light, wide, own, start, address.max(start), end.min(stop), event));\n        return;");
            at("lock: &FEED,\n        flight: &IN_FLIGHT,\n        unlocked,\n        noted: (unlocked && crate::cardzones::times()).then_some(NOTES),\n        staged: &STAGED,");
            assert_eq!(written.matches("STAGE_UNLOCKED").count(), 1);
            // The sends to the copy queue.
            for name in ["\npub(crate) fn take_for_send(", "\npub(crate) fn send("] {
                let send = body(code, name);
                assert!(
                    send.contains("let unlocked = STAGE_UNLOCKED.load(Ordering::Relaxed);")
                        && send.contains("drained(&FEED, &IN_FLIGHT, unlocked, number, card_buffer_of)"),
                    "{send}"
                );
            }
            // A host submission.
            assert!(body(code, "\npub(crate) fn before_lists() {")
                .contains("lists_met(&IN_FLIGHT, IN_PLACE.load(Ordering::Relaxed), WAIT.load(Ordering::Relaxed));"));
            // A change of the card's own ranges.
            assert!(body(code, "\npub fn cards_own(").contains("cards_own_into(&FEED, &IN_FLIGHT, || UNLOCKED.get().is_some(), joined);"));
            // An enqueue's batch.
            assert!(body(code, "\npub fn helpers_on() -> bool {").contains("{\n    HELPERS.load(Ordering::Relaxed)"));
            assert!(body(code, "\npub fn written_all(").contains("routed(ranges, |r| helpers_on() && on() && written_direct_all(r), written);"));
            let all = body(code, "\nfn written_direct_all(");
            assert!(all.contains("let Some(card) = UNLOCKED.get() else { return false };"), "{all}");
            assert!(all.contains("copier_of(WIDE.load(Ordering::Relaxed), crate::cardzones::times()), tally)"), "{all}");
        }

        /// The writers outside the feed's lock on card memory the CPU
        /// maps: the wide copy from every start in a 32-byte line and over
        /// its head, its turns and its tail, an unlocked write around the
        /// card's own ranges, and a batch shared with helper threads. The
        /// card reads each byte they wrote, and no other.
        #[test]
        #[ignore = "GPU: needs a D3D12 device with GPU_UPLOAD heaps; run only when no game is running"]
        fn the_card_reads_what_the_wide_copy_the_unlocked_write_and_a_shared_batch_wrote() {
            let _one = crate::cardwrite::tests::one_device_test();
            use crate::cardwrite::tests::{card_holds, devices, gpu_upload, no_debug_layer_error};
            const SIZE: u64 = 16 << 20;
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            static POOL: std::sync::LazyLock<fastcopy::Pool> = std::sync::LazyLock::new(|| fastcopy::Pool::new(2, std::time::Duration::from_micros(20)));
            let wide = std::arch::is_x86_feature_detected!("avx2");
            let title: &'static [u8] = leaked(SIZE as usize, |i| (i * 7 + i / 4096 + 3) as u8);
            let start = title.as_ptr() as usize;
            let mut ran = 0;
            // SAFETY: plain D3D12 calls on objects made here; every list is waited for.
            unsafe {
                for (backend, vendor, device) in devices() {
                    if !gpu_upload(&device) {
                        println!("{backend} (vendor {vendor:#06x}): skipped, no GPU_UPLOAD heaps");
                        continue;
                    }
                    let (buffer, _heap, card) = crate::cardwrite::mapped_uav_heap(&device, SIZE, 1 << 16).expect("the mapped heap");
                    let card: &'static crate::cardwrite::CardBytes = Box::leak(Box::new(card));
                    // The wide copy: each start in a line, lengths under and over the head, a turn and the tail.
                    let mut at = 4096usize;
                    let mut wrote = Vec::new();
                    for shift in 0..32usize {
                        for len in [1usize, 31, 63, 64, 127, 128, 255, 256, 257, 383, 1000, 4097] {
                            let to = at + shift;
                            let how = if wide { card.write_known_wide(to, start + to, len) } else { card.write_known(to, start + to, len) };
                            assert_eq!(how, crate::cardwrite::Wrote::Whole);
                            wrote.push((to, len));
                            at += 8192;
                        }
                    }
                    crate::cardwrite::fence();
                    let end = at;
                    let held = card_holds(&device, &buffer, 0, end as u64);
                    let mut expected = vec![0u8; end];
                    for &(to, len) in &wrote {
                        expected[to..to + len].copy_from_slice(&title[to..to + len]);
                    }
                    assert!(held == expected, "{backend}: the card does not hold what the wide copy ({wide}) wrote, and zeros beside");
                    // An unlocked write around two ranges of the card's own.
                    let (from, to) = (end + 100, end + (1 << 20) + 77);
                    let own = [(start + from + 5000, start + from + 9000), (start + from + 300_000, start + from + 300_001)];
                    write_unlocked(card, FLIGHT.enter(), None, None, wide, &own, start, start + from, start + to, Event::WriteBack);
                    assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
                    let held = card_holds(&device, &buffer, from as u64, (to - from) as u64);
                    let mut expected = title[from..to].to_vec();
                    expected[5000..9000].fill(0);
                    expected[300_000] = 0;
                    assert!(held == expected, "{backend}: the card does not hold what the unlocked write wrote");
                    // A batch of sixteen pieces on pages of their own, shared with two helpers.
                    let base = (to + (1 << 16)) & !0xFFFF;
                    let ranges: Vec<(usize, usize, Event)> = (0..16).map(|i| (start + base + i * (256 << 10) + 4096, 200_000, Event::TransientRelease)).collect();
                    let (shared, bytes) =
                        batch_into(card, FLIGHT.enter(), &POOL, fastcopy::MIN_BYTES, &[], (start, start + SIZE as usize), &ranges, copier_of(wide, false), |_, _| {});
                    assert_eq!((shared.is_some(), bytes), (true, 16 * 200_000), "{backend}: the batch was not shared");
                    assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
                    let held = card_holds(&device, &buffer, base as u64, 16 * (256 << 10));
                    let mut expected = vec![0u8; 16 * (256 << 10)];
                    for i in 0..16 {
                        let a = i * (256 << 10) + 4096;
                        expected[a..a + 200_000].copy_from_slice(&title[base + a..base + a + 200_000]);
                    }
                    assert!(held == expected, "{backend}: the card does not hold what the shared batch wrote");
                    no_debug_layer_error(backend, &device);
                    println!("{backend} (vendor {vendor:#06x}): the card read the wide copy ({wide}), the unlocked write and the shared batch (helped: {shared:?})");
                    ran += 1;
                }
            }
            assert!(ran > 0, "no adapter here has GPU_UPLOAD heaps: nothing was tested");
        }
    }

    /// `LEONIDA_FED_LIGHT_COUNTERS`: the unlocked writers count in stripes
    /// of their threads' own ([`Light`]).
    mod light_tests {
        use super::*;

        /// The code before the tests.
        fn code() -> String {
            let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
            source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests").to_string()
        }

        /// The item `name` begins in `code`, to the end of its `indent`.
        fn item<'a>(code: &'a str, name: &str, end: &str) -> &'a str {
            let from = code.find(name).unwrap_or_else(|| panic!("{name}"));
            &code[from..from + code[from..].find(end).unwrap_or_else(|| panic!("the end of {name}"))]
        }

        /// A light take in the layout of [`counts_now`]: the counts but the
        /// lock's time, then what was written in place but the time.
        fn as_counts(taken: [u64; PLACES]) -> Vec<u64> {
            let mut counts = taken[..WROTE_AT].to_vec();
            counts[HELD_NS] = 0;
            counts.extend_from_slice(&taken[WROTE_AT..WROTE_AT + 4]);
            counts
        }

        /// In force only where the heap is written in place with no lock of
        /// the feed's, and asked.
        #[test]
        fn the_light_counters_are_in_force_only_with_writes_outside_the_lock_and_asked() {
            let light = |asked: Asked| Asked { light: true, ..asked };
            let helpers = Asked { helpers: true, ..Asked::default() };
            for (asked, in_place, checking, want, why) in [
                (light(helpers), true, false, true, "the default's unlocked writes"),
                (light(Asked { unlocked: true, ..Asked::default() }), true, false, true, "unlocked writes"),
                (light(Asked::default()), true, false, false, "under the feed's lock"),
                (light(helpers), true, true, false, "with the check"),
                (light(helpers), false, false, false, "fed by copies"),
                (helpers, true, false, false, "not asked"),
            ] {
                assert_eq!(mode_of(in_place, checking, asked).light, want, "{why}");
            }
        }

        /// Two claims give two stripes; a stripe given back is claimed
        /// again; with none free, the shared one.
        #[test]
        fn a_stripe_has_one_owner_at_a_time() {
            static L: Light = Light::new();
            let a = L.claim();
            let b = L.claim();
            assert!(a < LIGHT_STRIPES && b < LIGHT_STRIPES && a != b, "{a} {b}");
            L.give_back(a);
            assert_eq!(L.claim(), a, "given back, claimed again");
            let mut all: Vec<usize> = (2..LIGHT_STRIPES).map(|_| L.claim()).collect();
            all.extend([a, b]);
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), LIGHT_STRIPES, "every stripe, once each");
            assert_eq!(L.claim(), LIGHT_STRIPES, "none free: the shared stripe");
        }

        /// A thread's stripe is given back when the thread ends, its counts
        /// kept; the next thread takes it over.
        #[test]
        fn a_threads_stripe_is_given_back_when_it_ends_and_its_counts_stay() {
            static L: Light = Light::new();
            let owned = std::thread::spawn(|| {
                let here = L.here();
                here.add(3, 5);
                here.add(WROTE_AT, 7);
                here.owned
            })
            .join()
            .expect("a thread");
            assert!(owned, "the thread owned a stripe");
            assert_eq!(L.claimed.load(Ordering::SeqCst), 0, "given back at the thread's end");
            let taken = L.taken();
            assert_eq!((taken[3], taken[WROTE_AT]), (5, 7));
            assert!(std::thread::spawn(|| {
                let here = L.here();
                here.add(3, 1);
                here.owned
            })
            .join()
            .expect("another thread"));
            assert_eq!(L.taken()[3], 1, "added to what the stripe held");
        }

        /// With every stripe owned, a thread counts on the shared stripe;
        /// the take sums every stripe, that one too.
        #[test]
        fn the_take_sums_every_stripe_the_shared_one_too() {
            static L: Light = Light::new();
            for i in 0..LIGHT_STRIPES {
                assert_eq!(L.claim(), i);
                Here { stripe: &L.stripes[i], owned: true }.add(1, 1);
            }
            let owned = std::thread::spawn(|| {
                let here = L.here();
                here.add(1, 1);
                here.owned
            })
            .join()
            .expect("a thread");
            assert!(!owned, "no stripe free: the shared one");
            assert_eq!(L.taken()[1], LIGHT_STRIPES as u64 + 1);
        }

        /// The take gives what was counted since the last take, and nothing
        /// when nothing was.
        #[test]
        fn the_take_gives_what_was_counted_since_the_last_one() {
            static L: Light = Light::new();
            let here = L.here();
            here.add(0, 2);
            here.add(PLACES - 1, 9);
            let taken = L.taken();
            assert_eq!((taken[0], taken[PLACES - 1], taken.iter().sum::<u64>()), (2, 9, 11));
            assert_eq!(L.taken(), [0; PLACES], "nothing since");
            here.add(0, 3);
            assert_eq!(L.taken()[0], 3);
        }

        /// Eight threads counting at once, each on its own stripe: the
        /// totals are exact.
        #[test]
        fn eight_threads_counting_at_once_give_exact_totals() {
            static L: Light = Light::new();
            const EACH: u64 = 100_000;
            let go = Arc::new(std::sync::Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let go = go.clone();
                    std::thread::spawn(move || {
                        let here = L.here();
                        go.wait();
                        for i in 0..EACH {
                            here.add(WROTE_AT, 1);
                            here.add(WROTE_AT + 1, i);
                        }
                        here.owned
                    })
                })
                .collect();
            for thread in threads {
                assert!(thread.join().expect("a thread"), "each thread owned a stripe");
            }
            let taken = L.taken();
            assert_eq!((taken[WROTE_AT], taken[WROTE_AT + 1]), (8 * EACH, 8 * (EACH * (EACH - 1) / 2)));
        }

        /// With the light counters an unlocked write counts what it counts
        /// with the shared ones, place by place, and leaves the shared ones
        /// alone.
        #[test]
        fn the_light_counters_count_what_the_shared_ones_count() {
            static L: Light = Light::new();
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            let _counted = counted();
            let title: &'static [u8] = leaked(0x4000, |i| (i * 13 + i / 256 + 5) as u8);
            let start = title.as_ptr() as usize;
            let own = vec![(start + 0x100, start + 0x200), (start + 0x800, start + 0x900)];
            let said = [
                (0, 0x1000, Event::TransientRetired),
                (0x1800, 0x2000, Event::WriteBack),
                (0x150, 0x40, Event::Flip),
                (0x3ff0, 0x100, Event::Material),
                (0x2000, 0x10, Event::RecordPool),
            ];
            let (card, _) = a_card(0x4000);
            let run = |light: Option<&'static Light>| {
                let before = counts_now();
                for (at, len, event) in said {
                    let (from, to) = (start + at, (start + at + len).min(start + 0x4000));
                    write_unlocked(card, FLIGHT.enter(), None, light, false, &own, start, from, to, event);
                }
                counts_now().iter().zip(&before).map(|(n, b)| n - b).collect::<Vec<u64>>()
            };
            let shared = run(None);
            assert!(shared.iter().filter(|&&n| n > 0).count() > 8, "{shared:?}");
            let left = run(Some(&L));
            assert!(left.iter().all(|&n| n == 0), "the shared counts untouched: {left:?}");
            assert_eq!(as_counts(L.taken()), shared, "the same counts");
            assert!(!FLIGHT.any(0) && !FLIGHT.any(1));
        }

        /// Eight threads writing with the light counters at once: every
        /// write and byte is counted.
        #[test]
        fn eight_threads_writing_with_the_light_counters_count_every_write() {
            static L: Light = Light::new();
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            const EACH: usize = 300;
            const PIECE: usize = 160;
            let _counted = counted();
            let title: &'static [u8] = leaked(8 * EACH * PIECE, |i| (i * 31 + 7) as u8);
            let (card, bytes) = a_card(title.len());
            let start = title.as_ptr() as usize;
            let go = Arc::new(std::sync::Barrier::new(8));
            let writers: Vec<_> = (0..8)
                .map(|t| {
                    let go = go.clone();
                    std::thread::spawn(move || {
                        go.wait();
                        for i in 0..EACH {
                            let from = start + (t * EACH + i) * PIECE;
                            write_unlocked(card, FLIGHT.enter(), None, Some(&L), false, &[], start, from, from + PIECE, Event::RecordPool);
                        }
                    })
                })
                .collect();
            for writer in writers {
                writer.join().expect("a writer");
            }
            assert!(bytes == title, "every byte landed");
            let taken = L.taken();
            let e = 2 * Event::RecordPool as usize;
            let (n, b) = ((8 * EACH) as u64, (8 * EACH * PIECE) as u64);
            assert_eq!((taken[WROTE_AT], taken[WROTE_AT + 1], taken[e], taken[e + 1]), (n, b, n, b));
        }

        /// With the light counters a submission still waits for an
        /// unlocked write that began before it, until that write has
        /// fenced; the write's counts are there after.
        #[test]
        fn with_the_light_counters_a_submission_still_waits_for_an_unlocked_write_that_began_before_it() {
            static L: Light = Light::new();
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            static AT: AtomicBool = AtomicBool::new(false);
            static GO: AtomicBool = AtomicBool::new(false);
            static SENT: AtomicBool = AtomicBool::new(false);
            let _counted = counted();
            let title: &'static [u8] = leaked(8192, |i| (i * 3 + 1) as u8);
            let (card, bytes) = a_card(8192);
            let start = title.as_ptr() as usize;
            let writer = std::thread::spawn(move || {
                BEFORE_FENCE.set(Some(|| stopped(&AT, &GO)));
                write_unlocked(card, FLIGHT.enter(), None, Some(&L), false, &[], start, start, start + 8192, Event::WriteBack);
            });
            assert!(until(|| AT.load(Ordering::SeqCst)), "the writer did not write");
            let submission = std::thread::spawn(|| {
                lists_met(&FLIGHT, true, true);
                SENT.store(true, Ordering::SeqCst);
            });
            assert!(
                until(|| FLIGHT.waiters.load(Ordering::SeqCst) == 1 || SENT.load(Ordering::SeqCst)),
                "the submission neither waited nor went on"
            );
            assert!(!SENT.load(Ordering::SeqCst), "the submission went on with a write not yet fenced");
            GO.store(true, Ordering::SeqCst);
            submission.join().expect("the submission");
            assert!(bytes == title, "the bytes are whole when the submission goes on");
            writer.join().expect("the writer");
            let taken = L.taken();
            let e = 2 * Event::WriteBack as usize;
            assert_eq!((taken[WROTE_AT], taken[WROTE_AT + 1], taken[e], taken[e + 1]), (1, 8192, 1, 8192));
        }

        /// A batch's tally with the light counters lands on the thread's
        /// stripe at the places the shared one counts, and leaves the
        /// shared counts alone.
        #[test]
        fn a_batchs_tally_counts_light_where_the_shared_one_counts() {
            static L: Light = Light::new();
            let _counted = counted();
            let e = 2 * Event::TransientRelease as usize;
            let steps = [(WROTE_AT, 1), (WROTE_AT + 1, 4096), (e, 1), (e + 1, 4096), (FAULTED, 1), (WROTE_AT + 2, 1), (REFUSED, 1), (REFUSED + 1, 30)];
            let before = counts_now();
            for (at, n) in steps {
                tally_into(None, at, n);
            }
            let shared: Vec<u64> = counts_now().iter().zip(&before).map(|(n, b)| n - b).collect();
            let wrote_outside = WROTE[2].load(Ordering::Relaxed);
            let here = Some(L.here());
            let before = counts_now();
            for (at, n) in steps {
                tally_into(here, at, n);
            }
            assert_eq!(counts_now(), before, "the shared counts untouched");
            assert_eq!(WROTE[2].load(Ordering::Relaxed), wrote_outside);
            let taken = L.taken();
            assert_eq!(as_counts(taken), shared);
            assert_eq!(taken[WROTE_AT + 2], 1);
        }

        /// The frame line adds the light take to the shared counts, place
        /// by place.
        #[test]
        fn the_frame_line_adds_the_light_take_to_the_shared_counts() {
            static L: Light = Light::new();
            let here = L.here();
            let m = 2 * Event::Material as usize;
            here.add(m, 3);
            here.add(WROTE_AT + 1, 500);
            here.add(WROTE_AT + 4, 77);
            let mut c = [0u64; 2 * EVENTS + 6];
            c[m] = 10;
            c[REFUSED] = 1;
            let wrote = [4, 1000, 0, 0, 5];
            let mut want = c;
            want[m] = 13;
            assert_eq!(with_light(&L, c, wrote), (want, [4, 1500, 0, 0, 82]));
            assert_eq!(with_light(&L, c, wrote), (c, wrote), "nothing counted since");
        }

        /// The light path as designed: an owned stripe's add is a plain load
        /// and store (no locked instruction); the hand-off of a stripe is
        /// ordered (x86 compiles a Relaxed and a Release store alike, and a
        /// Relaxed and an Acquire exchange, so only the source shows it);
        /// the light counts come after the writer has fenced and left the
        /// count; the entry points and the frame line read the switch's
        /// static as the first fill set it.
        #[test]
        fn the_light_path_reads_as_designed() {
            let code = code();
            let add = item(&code, "\n    fn add(self, at: usize, n: u64) {", "\n    }\n");
            let at = |what: &str| add.find(what).unwrap_or_else(|| panic!("`{what}` in {add}"));
            // Pins the owned arm as a plain load and store, the shared arm as the one locked add (M10); exact text, so a reflow breaks it on purpose.
            assert!(at("if self.owned {") < at("c.store(c.load(Ordering::Relaxed).wrapping_add(n), Ordering::Relaxed);"), "{add}");
            assert!(at("c.store(c.load(Ordering::Relaxed).wrapping_add(n), Ordering::Relaxed);") < at("} else {"), "{add}");
            assert!(at("} else {") < at("c.fetch_add(n, Ordering::Relaxed);"), "{add}");
            assert_eq!(add.matches("fetch_add").count(), 1, "the shared stripe's add alone is locked: {add}");
            // Pins the give-back's Release (M6a), which x86 compiles as a Relaxed one; exact text, so a reflow breaks it on purpose.
            assert!(item(&code, "\n    fn give_back(&self, i: usize) {", "\n    }\n").contains("self.claimed.fetch_and(!(1u64 << i), Ordering::Release);"));
            // Pins the claim's Acquire exchange (M6b), which x86 compiles as a Relaxed one; exact text, so a reflow breaks it on purpose.
            assert!(item(&code, "\n    fn claim(&self) -> usize {", "\n    }\n").contains("self.claimed.compare_exchange_weak(map, map | 1 << i, Ordering::Acquire, Ordering::Relaxed)"));
            let write = item(&code, "\nfn write_unlocked(", "\n}\n");
            let at = |what: &str| write.find(what).unwrap_or_else(|| panic!("`{what}` in {write}"));
            assert!(at("crate::cardwrite::fence();") < at("drop(guard);"), "{write}");
            assert!(at("drop(guard);") < at("if let Some(light) = light {"), "the light counts after the count is left: {write}");
            assert!(at("if let Some(light) = light {") < at("return;") && at("return;") < at("WROTE.iter()"), "then not the shared ones: {write}");
            let all = item(&code, "\nfn written_direct_all(", "\n}\n");
            let at = |what: &str| all.find(what).unwrap_or_else(|| panic!("`{what}` in {all}"));
            assert!(at("let guard = IN_FLIGHT.enter();") < at("let here = LIGHT.load(Ordering::Relaxed).then(|| LIGHT_COUNTS.here());"), "{all}");
            at("let tally = |at: usize, n: u64| tally_into(here, at, n);");
            // (Named apart: `crate::host`'s test finds the frame line's head once in this file.)
            let line = item(&code, &format!("\npub(crate) fn {}(frames: f64) {{", "line"), "\n}\n");
            let at = |what: &str| line.find(what).unwrap_or_else(|| panic!("`{what}` in {line}"));
            // Pins the frame line's merge of the light take (M14); exact text, so a reflow breaks it on purpose.
            let merged = "let (c, wrote) = if LIGHT.load(Ordering::Relaxed) { with_light(&LIGHT_COUNTS, c, wrote) } else { (c, wrote) };";
            assert!(at("let wrote = WROTE.each_ref().map(|c| c.swap(0, Ordering::Relaxed));") < at(merged), "{line}");
            assert!(at(merged) < at("let fed = fed_minute(fed_counts(&c), wrote,"), "{line}");
            assert!(item(&code, "\npub(crate) fn in_force() -> Vec<&'static str> {", "\n}\n")
                .contains("if LIGHT.load(Ordering::Relaxed) {\n        switches.push(\"LEONIDA_FED_LIGHT_COUNTERS\");\n    }"));
            assert_eq!(code.matches("LIGHT.store(").count(), 1, "set in the first fill alone");
            // The minute line's state of the light counters, said only where the switch is in force.
            assert!(item(&code, "\npub(crate) fn light_line() -> Option<String> {", "\n}\n").contains("LIGHT.load(Ordering::Relaxed).then(|| light_line_of(&LIGHT_COUNTS))"));
        }

        /// A give-back counts itself in `given` after its bit is cleared, with
        /// `Release`: a thread that finds the count moved finds the bit
        /// cleared (counted first, a look could find the bit still set and
        /// keep the new count, and stay on the shared stripe while a stripe
        /// is free; the overflow test's barriers cannot show that race).
        #[test]
        fn a_give_back_is_counted_after_its_bit_is_cleared() {
            let code = code();
            let back = item(&code, "\n    fn give_back(&self, i: usize) {", "\n    }\n");
            // Pins the bit cleared before `given` is counted, the count with Release (x86 compiles it as Relaxed); exact text, so a reflow breaks it on purpose.
            let cleared = back.find("self.claimed.fetch_and(!(1u64 << i), Ordering::Release);").unwrap_or_else(|| panic!("{back}"));
            let counted = back.find("self.given.fetch_add(1, Ordering::Release);").unwrap_or_else(|| panic!("{back}"));
            assert!(cleared < counted, "{back}");
        }

        /// A look reads `given` with `Acquire` before it claims, and a count
        /// compares it with `Acquire` too: a give-back the look did not see
        /// makes the next count look again (read after the claim, a
        /// give-back between the two would be lost until the next one).
        #[test]
        fn a_look_reads_the_give_backs_before_it_claims() {
            let code = code();
            let look = item(&code, "\n    fn claimed_for(&'static self, owned: &Owned) -> usize {", "\n    }\n");
            // Pins `given` read with Acquire before the claim; exact text, so a reflow breaks it on purpose.
            let read = look.find("let given = self.given.load(Ordering::Acquire);").unwrap_or_else(|| panic!("{look}"));
            let claim = look.find("let i = self.claim();").unwrap_or_else(|| panic!("{look}"));
            assert!(read < claim, "{look}");
            // Pins the count's comparison with Acquire (x86 compiles it as Relaxed); exact text, so a reflow breaks it on purpose.
            assert!(item(&code, "\n    fn here(&'static self) -> Here {", "\n    }\n").contains("self.given.load(Ordering::Acquire) == given"));
        }

        /// A thread that found no stripe free counts on the shared one and
        /// does not look for a free stripe at each count: it looks again
        /// only once a stripe has been given back, and then takes it.
        #[test]
        fn an_overflow_thread_claims_once_until_a_stripe_is_given_back() {
            static L: Light = Light::new();
            for i in 0..LIGHT_STRIPES {
                assert_eq!(L.claim(), i);
            }
            let (looked, back) = (Arc::new(std::sync::Barrier::new(2)), Arc::new(std::sync::Barrier::new(2)));
            let thread = {
                let (looked, back) = (looked.clone(), back.clone());
                std::thread::spawn(move || {
                    let claims = CLAIMS.get();
                    for _ in 0..1000 {
                        let here = L.here();
                        assert!(!here.owned, "none free: the shared stripe");
                        here.add(WROTE_AT, 1);
                    }
                    let while_none_free = CLAIMS.get() - claims;
                    looked.wait();
                    back.wait();
                    let here = L.here();
                    for _ in 0..1000 {
                        L.here().add(WROTE_AT, 1);
                    }
                    (while_none_free, CLAIMS.get() - claims, here.owned, std::ptr::eq(here.stripe, &L.stripes[5]))
                })
            };
            looked.wait();
            L.give_back(5);
            back.wait();
            assert_eq!(
                thread.join().expect("the thread"),
                (1, 2, true, true),
                "one look while none was free, one more after the give-back, then the stripe given back"
            );
            assert_eq!(L.taken()[WROTE_AT], 2000);
        }

        /// The minute line's state of the light counters: the stripes owned
        /// now, and the writes in place counted since the start on stripes
        /// of their threads' own and on the shared one, the take aside;
        /// under 200 characters with its indent, whatever the counts.
        #[test]
        fn the_light_line_says_the_stripes_owned_and_where_the_writes_were_counted() {
            static L: Light = Light::new();
            let line = |own: u64, shared: u64, owned: u32| {
                format!(
                    "the fed heap's light counters (LEONIDA_FED_LIGHT_COUNTERS): {owned} of 64 stripes owned; writes in place since the \
                     start on own stripes {own}, on the shared one {shared}"
                )
            };
            assert_eq!(light_line_of(&L), line(0, 0, 0));
            assert!(std::thread::spawn(|| {
                let here = L.here();
                here.add(WROTE_AT, 5);
                here.add(WROTE_AT + 1, 999);
                here.owned
            })
            .join()
            .expect("a thread"));
            assert_eq!(light_line_of(&L), line(5, 0, 0), "the thread ended: its stripe given back, its counts kept");
            for _ in 0..LIGHT_STRIPES {
                assert!(L.claim() < LIGHT_STRIPES);
            }
            assert!(!std::thread::spawn(|| {
                let here = L.here();
                here.add(WROTE_AT, 3);
                here.owned
            })
            .join()
            .expect("a thread"));
            assert_eq!(light_line_of(&L), line(5, 3, 64));
            let _ = L.taken();
            assert_eq!(light_line_of(&L), line(5, 3, 64), "since the start: a take changes nothing");
            Here { stripe: &L.stripes[7], owned: true }.add(WROTE_AT, u64::MAX / 2);
            Here { stripe: &L.stripes[LIGHT_STRIPES], owned: false }.add(WROTE_AT, u64::MAX / 2);
            assert!(light_line_of(&L).len() + 2 <= 200, "{}", light_line_of(&L));
        }

        /// (From the second review.) More light writers than in-flight
        /// shards at once: at least two share a shard, and every entry and
        /// leave still counts: the count of writes in flight comes back to
        /// 0 (a leave by plain load and store would lose some).
        #[test]
        fn light_writers_sharing_in_flight_shards_leave_the_count_empty() {
            static L: Light = Light::new();
            static FLIGHT: WritesInFlight = WritesInFlight::new();
            const THREADS: usize = 2 * IN_FLIGHT_SHARDS + 1;
            const EACH: usize = 2000;
            const PIECE: usize = 64;
            let _counted = counted();
            let title: &'static [u8] = leaked(THREADS * PIECE, |i| (i * 7 + 3) as u8);
            let (card, bytes) = a_card(title.len());
            let start = title.as_ptr() as usize;
            let go = Arc::new(std::sync::Barrier::new(THREADS));
            let writers: Vec<_> = (0..THREADS)
                .map(|t| {
                    let go = go.clone();
                    std::thread::spawn(move || {
                        go.wait();
                        let from = start + t * PIECE;
                        for _ in 0..EACH {
                            write_unlocked(card, FLIGHT.enter(), None, Some(&L), false, &[], start, from, from + PIECE, Event::RecordPool);
                        }
                    })
                })
                .collect();
            for writer in writers {
                writer.join().expect("a writer");
            }
            assert!(bytes == title, "every byte landed");
            let left: Vec<usize> = FLIGHT.shards.iter().flat_map(|s| s.0.iter().map(|c| c.load(Ordering::SeqCst))).collect();
            assert!(left.iter().all(|&n| n == 0), "the count of writes in flight came back to 0: {left:?}");
            assert_eq!(L.taken()[WROTE_AT], (THREADS * EACH) as u64);
        }
    }

    /// One at a time for the tests that read the feed's counts ([`WROTE`],
    /// [`COUNTS`], `REWRITTEN`): they are the process's.
    fn counted() -> std::sync::MutexGuard<'static, ()> {
        static COUNTED: Mutex<()> = Mutex::new(());
        COUNTED.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wrote() -> [u64; 5] {
        WROTE.each_ref().map(|c| c.load(Ordering::Relaxed))
    }

    fn over(memory: &mut [u8]) -> crate::cardwrite::CardBytes {
        // SAFETY: the test's own bytes, written by this thread only.
        unsafe { crate::cardwrite::CardBytes::new(memory.as_mut_ptr(), memory.len()) }.expect("a mapping")
    }

    /// Written in place without the check: a range is counted with its
    /// bytes; one whose title memory cannot be read goes in as zeros and is
    /// counted as a faulted read too; one outside the mapping is counted
    /// apart, with no byte.
    #[test]
    fn a_range_written_in_place_is_counted_and_one_that_cannot_be_read_goes_in_as_zeros() {
        let _counted = counted();
        let title: Vec<u8> = (0..4096u32).map(|i| (i * 5 + 1) as u8).collect();
        let mut card_memory = vec![0xAAu8; 4096];
        let mut feed = Feed::empty();
        feed.inplace = Some(over(&mut card_memory));
        let mut made: Option<Made> = None;
        let faulted = COUNTS[FAULTED].load(Ordering::Relaxed);
        let faults = || COUNTS[FAULTED].load(Ordering::Relaxed) - faulted;
        // The null page is not readable: a heap that "starts" at 0.
        assert!(feed.queue(0, 16, 80, &mut made).is_ok());
        assert_eq!((feed.wrote, faults()), ([1, 64, 0, 0, 0], 1), "zeros went in: written, and a faulted read");
        assert_eq!(&card_memory[16..80], &[0; 64]);
        assert!(card_memory[..16].iter().chain(&card_memory[80..]).all(|&b| b == 0xAA));
        let start = title.as_ptr() as usize;
        assert!(feed.queue(start, start + 200, start + 500, &mut made).is_ok());
        assert_eq!((feed.wrote, faults()), ([2, 364, 0, 0, 0], 1), "a range read whole is no faulted read");
        assert_eq!(&card_memory[200..500], &title[200..500]);
        assert!(feed.queue(start, start + 4090, start + 4100, &mut made).is_ok());
        assert_eq!((feed.wrote, faults()), ([2, 364, 1, 0, 0], 1), "outside the mapping: counted apart, no byte");
        assert!(card_memory[4090..].iter().all(|&b| b == 0xAA));
        assert!(feed.unfenced && feed.queued.is_empty() && made.is_none());
    }

    /// The first fill is written in place and is no range taken at an
    /// announcement: the frame line's and the minute line's "written in
    /// place" leave it out, so that they read against the ranges taken.
    /// The fill answers with what it wrote.
    #[test]
    fn the_first_fill_is_not_counted_among_the_ranges_written_in_place() {
        static LOCK: Mutex<Feed> = Mutex::new(Feed::empty());
        let _counted = counted();
        let title: Vec<u8> = (0..8192u32).map(|i| (i * 11 + 5) as u8).collect();
        let mut card_memory = vec![0xAAu8; 8192];
        let start = title.as_ptr() as usize;
        let mut made: Option<Made> = None;
        let before = wrote();
        let since = || {
            let now = wrote();
            [now[0] - before[0], now[1] - before[1], now[2] - before[2]]
        };
        {
            let mut feed = Held(LOCK.lock().unwrap());
            feed.inplace = Some(over(&mut card_memory));
            let filled = feed.first_fill(start, start + 8192, &mut made).ok().expect("written in place");
            assert_eq!(filled[..4], [1, 8192, 0, 8192], "the fill answers what it wrote, and what of it was timed");
        }
        assert_eq!(card_memory, title, "the fill is in the mapping");
        assert_eq!(since(), [0, 0, 0], "and is not among the ranges written at announcements");
        {
            let mut feed = Held(LOCK.lock().unwrap());
            assert!(feed.queue(start, start + 16, start + 48, &mut made).is_ok());
            assert!(feed.queue(start, start + 8190, start + 8200, &mut made).is_ok());
            assert_eq!(since(), [0, 0, 0], "counted when the lock is let go, with the fence");
        }
        assert_eq!(since(), [1, 32, 1], "an announced range is, and one outside the mapping apart");
        assert!(made.is_none());
    }

    /// With the check, a range written in place goes title memory -> model
    /// -> mapping (the mapping is never read: the model is what the card
    /// holds), and is counted as without the check; a range outside the
    /// mapping is counted apart.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn with_the_check_a_range_written_in_place_goes_through_the_model() {
        let _counted = counted();
        let title: Vec<u8> = (0..8192u32).map(|i| (i * 3 + 7) as u8).collect();
        // A mapping shorter than the heap, to show a range outside it.
        let mut card_memory = vec![0xAAu8; 4096];
        let mut feed = Feed::empty();
        feed.inplace = Some(over(&mut card_memory));
        feed.model = Some(vec![0x55; 8192]);
        let start = title.as_ptr() as usize;
        let mut made: Option<Made> = None;
        assert!(feed.queue(start, start + 100, start + 356, &mut made).is_ok());
        assert_eq!(feed.wrote, [1, 256, 0, 0, 0]);
        let model = feed.model.as_ref().expect("the model");
        assert_eq!(&model[100..356], &title[100..356], "the model took the bytes");
        assert!(model[..100].iter().chain(&model[356..]).all(|&b| b == 0x55));
        assert_eq!(&card_memory[100..356], &title[100..356], "and the mapping holds the model's");
        assert!(card_memory[..100].iter().chain(&card_memory[356..]).all(|&b| b == 0xAA));
        assert!(feed.queue(start, start + 4000, start + 4200, &mut made).is_ok());
        assert_eq!(feed.wrote, [1, 256, 1, 0, 0], "outside the mapping: counted apart, no byte counted written");
        assert!(card_memory[356..].iter().all(|&b| b == 0xAA));
        assert!(feed.unfenced && feed.queued.is_empty() && made.is_none());
    }

    /// The census as the check feeds and reads it: a read noted at a list's
    /// submission ([`compare_in`]), then an announced range whose title
    /// bytes changed under it ([`Feed::queue`]), is counted with its bytes
    /// before the model takes them, and said by the report's line.
    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_census_counts_a_change_announced_under_a_read_noted_at_a_lists_submission() {
        let _counted = counted();
        let mut title: Vec<u8> = (0..12288u32).map(|i| (i * 7 + 3) as u8).collect();
        let start = title.as_ptr() as usize;
        let mut card_memory = vec![0u8; 12288];
        let mut feed = Feed::empty();
        feed.inplace = Some(over(&mut card_memory));
        // What the card holds: title memory as it is now.
        feed.model = Some(title.clone());
        // A list of a submission that never finishes here reads 100 bytes
        // of the heap's second page.
        let sent = Sent { queue: usize::MAX, held: false, number: u64::MAX, recorded: 0 };
        compare_in(&mut feed, (start, start + title.len()), &[((start + 4196) as u64, 100, ("a test's read", None))], sent);
        assert_eq!(feed.inflight.noted.len(), 1, "the read is noted for the census");
        let _ = rewritten_line(1.0);
        // The title changes three bytes of that page and one of the first,
        // and announces both pages.
        for at in [100, 5000, 5001, 8000] {
            title[at] ^= 0xFF;
        }
        let mut made: Option<Made> = None;
        assert!(feed.queue(start, start, start + 8192, &mut made).is_ok());
        assert_eq!(&feed.model.as_ref().expect("the model")[..8192], &title[..8192]);
        assert_eq!(&card_memory[..8192], &title[..8192]);
        // The same bytes announced again change nothing under the read.
        assert!(feed.queue(start, start, start + 8192, &mut made).is_ok());
        let line = rewritten_line(1.0);
        assert!(line.contains("1.00 announced ranges changed 3 bytes in 4 KiB pages"), "{line}");
        assert!(line.contains("0.00 reads not noted"), "{line}");
        let again = rewritten_line(1.0);
        assert!(again.contains("0.00 announced ranges changed 0 bytes"), "the counts begin anew at each line: {again}");
    }

    /// The census takes an announced range's title bytes into one buffer
    /// the feed keeps, not into one made at each range (under the feed's
    /// lock).
    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_census_takes_title_bytes_into_a_buffer_the_feed_keeps() {
        let _counted = counted();
        let title: Vec<u8> = (0..8192u32).map(|i| (i * 7 + 3) as u8).collect();
        let start = title.as_ptr() as usize;
        let mut card_memory = vec![0u8; 8192];
        let mut feed = Feed::empty();
        feed.inplace = Some(over(&mut card_memory));
        feed.model = Some(title.clone());
        let mut made: Option<Made> = None;
        assert!(feed.queue(start, start, start + 8192, &mut made).is_ok());
        assert_eq!(feed.census.capacity(), 0, "no read is noted: nothing is taken to compare");
        let sent = Sent { queue: usize::MAX, held: false, number: u64::MAX, recorded: 0 };
        compare_in(&mut feed, (start, start + title.len()), &[((start + 4196) as u64, 100, ("a test's read", None))], sent);
        assert!(feed.queue(start, start, start + 8192, &mut made).is_ok());
        let kept = feed.census.capacity();
        assert!(kept >= 8192);
        assert!(feed.queue(start, start + 16, start + 32, &mut made).is_ok());
        assert_eq!(feed.census.capacity(), kept, "the same buffer for a shorter range");
        let line = rewritten_line(1.0);
        assert!(line.contains("0.00 announced ranges changed 0 bytes"), "nothing changed under the read: {line}");
    }

    /// What the feed says of itself holds for both ways it feeds: the
    /// frame line names ranges taken, not copies queued (written in place
    /// nothing is queued), and no text claims that every submission takes
    /// the feed's lock or that the fence orders a submission (in place no
    /// submission takes the lock: the title's own order does that).
    #[test]
    fn the_feeds_texts_hold_written_in_place_too() {
        let source = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        assert!(code.len() < source.len(), "the tests were not found");
        let flat: String = code.replace("\n//! ", " ").replace("\n/// ", " ").replace("\n    /// ", " ");
        assert!(!code.contains("copies queued (MB)"));
        assert!(code.contains("the fed graphics heap per frame: ranges taken (MB), copied or written in place, at cache write-backs"));
        for overclaim in ["every submission takes", "or submits a list, must find them on the card"] {
            assert!(!flat.contains(overclaim), "`{overclaim}`");
        }
        assert!(flat.contains("the title announces a range before it submits the lists that read it"));
    }

    /// The census's line says what it bounds and what it does not see.
    #[test]
    fn the_census_line_names_the_reads_it_does_not_see() {
        let line = rewritten_words(2.0, 300.0, 0.5);
        assert!(line.contains("2.00 announced ranges changed 300 bytes in 4 KiB pages"), "{line}");
        assert!(line.contains("0.50 reads not noted, the note full"), "{line}");
        assert!(line.contains("an upper bound per page over the reads the check notes"), "{line}");
        for unseen in [
            "unordered-access views",
            "a copy's destination",
            "the view heap's views picked by index",
            "whole copies read for ray tracing",
            "asks of no declared size",
            "asks wider than 1048576 bytes",
        ] {
            assert!(line.contains(unseen), "`{unseen}` is not named: {line}");
        }
        assert!(line.contains("\"not compared\""), "it points at the reads line's counts: {line}");
        assert!(!line.contains("(an upper bound: a page counts whole"), "the old wording, which claimed a bound over all reads: {line}");
        assert!(line.lines().all(|l| l.len() <= 200), "{line}");
    }

    /// A page's count holds every note kept: with the note full of reads
    /// of one page, all landed but the last, the page is still read.
    #[test]
    fn a_page_every_kept_note_reads_is_still_read_while_the_last_is_in_flight() {
        let mut flying = InFlight::new();
        let heap = 8 << 10;
        for number in 1..=InFlight::MOST as u64 {
            flying.sent(heap, number, 0, 1);
        }
        assert_eq!(flying.full, 0, "every one was kept");
        flying.landed(InFlight::MOST as u64 - 1);
        assert_eq!(flying.noted.len(), 1);
        assert_eq!(flying.rewritten(0, &[0u8; 8], &[1u8; 8]), 8, "the last submission still reads the page");
        flying.landed(InFlight::MOST as u64);
        assert_eq!(flying.rewritten(0, &[0u8; 8], &[1u8; 8]), 0);
    }
}
