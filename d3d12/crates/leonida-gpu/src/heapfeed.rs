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
//! queue (`crate::copy_queue`), and the submission's queue waits for them
//! (`crate::copy_queue::behind`). Nothing comes back from the card
//! and nothing is compared: the card's own writes live in the card buffer
//! alone, and the ranges the card alone writes (the title's frame heaps 4
//! and 5, [`cards_own`]) are never a copy's destination.
//!
//! The feed knows nothing of the title's structures: the hooks turn the
//! title's calls into byte ranges.
//!
//! The feed's lock protects what the feed holds; upload memory is made with
//! no lock held, since every submission takes the lock, and the range it
//! was made for is worked out again under the lock before it is cut
//! (`Feed`).
//!
//! Diagnostics builds, `LEONIDA_EVENT_MEMORY=check`: the feed keeps a model in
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
//! title already wrote for a later frame. So each differing range is
//! counted by the heap's part it lies in and by how many frame-heap flips
//! lie between the recording of the list's binds and its submission
//! ([`READS_BY`]); it is followed ([`Follow`]) to the announcements that
//! cover the runs of its differing bytes afterwards (before the list's
//! flight landed or by which flip, and whether the announcement carried the
//! bytes the list was sent beside, or none within [`FOLLOW_FLIPS`] flips),
//! and the outcomes are counted when it is settled ([`SETTLED`]). The bytes
//! that differ at a flip are crossed with the ranges lists read since the
//! flip before: a difference at a flip that a list read is the one that
//! matters ([`CROSS`]). The lines carry counters and names of the heap's
//! parts only, no address of the title's memory.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use crate::staging::{Made, Piece, Staging, Want};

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
    crate::event_memory::on() && HOOKED.load(Ordering::Relaxed) && !NOT_FED.load(Ordering::Acquire)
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
             for this build (`leonida_loader::heap_events`)",
        );
        return false;
    }
    // Taken from the other PC port of the same title (GPL-3.0-or-later, credited in the README):
    // the runtime's views must show all of the heap's memory.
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
    pub(crate) pieces: u32,
}

/// The card buffer and what it is of.
struct Heap {
    /// Title memory `[start, end)`: the heap's title buffer.
    start: usize,
    end: usize,
    /// The card buffer ([`Card`]).
    card: &'static Card,
}

/// What the feed holds, under one lock: an announcement takes its bytes and
/// queues its copy under it, so the copies are queued in the order the
/// bytes were taken, whatever threads announce.
///
/// The lock protects what the feed holds; the host's calls that make memory
/// (upload memory, `crate::staging`) are made with no lock held, since every
/// submission takes this lock ([`take_for_send`]). Where a range needs upload memory
/// not yet made, the announcement lets the lock go, has it made, takes the
/// lock again and goes on from that range ([`written`], [`fill`]).
struct Feed {
    heap: Option<Heap>,
    queued: Vec<Queued>,
    staging: Staging,
    /// The ranges the card alone writes, `[from, to)`, sorted and apart
    /// ([`cards_own`]).
    cards_own: Vec<(usize, usize)>,
    /// The heap's named parts ([`regions`]), for the check's report.
    #[cfg(feature = "diagnostics")]
    regions: Vec<Region>,
    /// With the check ([`check_on`]): the heap's bytes as the feed queued
    /// them, from the heap's start.
    #[cfg(feature = "diagnostics")]
    model: Option<Vec<u8>>,
    /// With the check: the differing ranges of lists' reads being followed to the announcements that cover them.
    #[cfg(feature = "diagnostics")]
    follow: Follow,
    /// With the check: the ranges (title addresses, `[from, to)`) lists' binds read since the last flip, for the
    /// bytes that differ at it ([`CROSS`]); merged when they grow.
    #[cfg(feature = "diagnostics")]
    read_since: Vec<(usize, usize)>,
}

impl Feed {
    /// Nothing held yet. Its pieces are cut exactly (`Staging::exact`), where the model's round to 16: the copies of
    /// adjacent ranges queued one after the other then touch in their upload buffer too, and the copy queue joins them.
    const fn new() -> Feed {
        Feed {
            heap: None,
            queued: Vec::new(),
            staging: Staging::exact("upload memory of the fed graphics heap", uploads_made),
            cards_own: Vec::new(),
            #[cfg(feature = "diagnostics")]
            regions: Vec::new(),
            #[cfg(feature = "diagnostics")]
            model: None,
            #[cfg(feature = "diagnostics")]
            follow: Follow::new(),
            #[cfg(feature = "diagnostics")]
            read_since: Vec::new(),
        }
    }
}

static FEED: Mutex<Feed> = Mutex::new(Feed::new());

/// The transient pool's title range `[from, to)` ([`transient_pool`]).
static TRANSIENT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The title's transient pool is `[range.0, range.1)` of title memory: the
/// check leaves it out ([`flipped`]).
pub fn transient_pool(range: (usize, usize)) {
    TRANSIENT[0].store(range.0 as u64, Ordering::Relaxed);
    TRANSIENT[1].store(range.1 as u64, Ordering::Relaxed);
}

/// `LEONIDA_EVENT_MEMORY=check` (diagnostics builds): the check of what went up
/// against title memory, at each flip and at each list's submission.
#[cfg(feature = "diagnostics")]
pub(crate) fn check_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(crate::event_memory::checking)
}

/// A line of the check: at the info level with `LEONIDA_EVENT_MEMORY=check`, where a tester reads it, at the
/// debug level otherwise.
macro_rules! check_line {
    ($($arg:tt)*) => {
        if crate::event_memory::checking() {
            tracing::info!($($arg)*)
        } else {
            tracing::debug!($($arg)*)
        }
    };
}

/// Whether a line of the check may go out now: with `LEONIDA_EVENT_MEMORY=check` at most one a second for the
/// line that asks (`last` is its own clock, in milliseconds since the first ask, plus one); always otherwise.
fn check_line_due(last: &AtomicU64) -> bool {
    if !crate::event_memory::checking() {
        return true;
    }
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1;
    let before = last.load(Ordering::Relaxed);
    (before == 0 || now.saturating_sub(before) >= 1000)
        && last.compare_exchange(before, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

fn feed() -> std::sync::MutexGuard<'static, Feed> {
    FEED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The heap's title range `[start, end)` once its card buffer is made (0, 0
/// before): asked with no lock. Set once, under the feed's lock.
static RANGE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether copies are queued (asked at every submission).
static QUEUED: AtomicBool = AtomicBool::new(false);

/// Since the last frame line: per [`Event`], copies queued and their bytes;
/// then ranges refused (in the card's own memory) and their bytes; ranges
/// dropped before the card buffer was made and their bytes; reads of title
/// memory that faulted and went through the kernel; microseconds the
/// feed's lock was held by announcements.
static COUNTS: [AtomicU64; 2 * EVENTS + 6] = [const { AtomicU64::new(0) }; 2 * EVENTS + 6];
const REFUSED: usize = 2 * EVENTS;
const DROPPED: usize = 2 * EVENTS + 2;
const FAULTED: usize = 2 * EVENTS + 4;
const HELD_US: usize = 2 * EVENTS + 5;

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
    // SAFETY: `dst` is mapped upload memory of `len` bytes, written only
    // by this thread under the feed's lock.
    let into = unsafe { std::slice::from_raw_parts_mut(dst, len) };
    if !crate::host::read_into(src as *const u8, into) {
        count(FAULTED, 1);
        into.fill(0);
    }
}

/// Whether a consecutive queued copy `(arena, offset, at, len)` from the same
/// staging arena buffer can be coalesced into the previous entry `(prev_arena,
/// prev_offset, prev_at, prev_len, prev_pieces)` without introducing any gap.
#[allow(clippy::too_many_arguments)] // the model's signature; ours denies clippy's warnings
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

impl Feed {
    /// Appends a queued copy, coalescing with the previous entry when both
    /// come from the same staging arena and touch contiguously in both upload
    /// offset and card-buffer destination.
    ///
    /// Ours: the spans are asked before the buffers are compared (the model
    /// compares the buffers first). Equal arenas mean one buffer, whose
    /// interfaces compare by pointer; two buffers of different arenas, or a
    /// buffer of its own, would be compared through `QueryInterface` on both.
    fn push_queued(&mut self, buffer: ID3D12Resource, offset: u64, arena: Option<usize>, at: u64, len: u64) {
        if let Some(prev) = self.queued.last_mut()
            && let Some(merged_len) =
                can_coalesce_span(prev.arena, prev.offset, prev.at, prev.len, prev.pieces, arena, offset, at, len)
            && prev.buffer == buffer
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
    fn queue(&mut self, start: usize, from: usize, to: usize, made: &mut Option<Made>) -> Result<(), Want> {
        let len = (to - from) as u64;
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
}

/// No upload memory could be made for a range of the heap: it did not go
/// up (said once).
fn no_upload_memory() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| tracing::warn!("the fed graphics heap: no upload memory; a range did not go up (said once)"));
}

/// The fed heap `shadow` (`Shadow::fed`) is made: it is registered, and its
/// whole range goes up from title memory, under the feed's lock (an
/// announcement is then either before it, and inside it, or after it, and
/// queued). Its upload memory is made first with no lock held
/// ([`Feed`]); the lock is then taken again, and if another fill came first
/// what was made is dropped with the lock let go. False if no upload memory
/// could be had for it (the heap is then not fed), or if another fill came
/// first.
fn fill(card: &'static Card) -> bool {
    let (start, len) = (card.start, card.end - card.start);
    let (start, end) = (start, (start + len));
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
        if let Err(want) = feed.queue(start, start, end, &mut made) {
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
        #[cfg(feature = "diagnostics")]
        if check_on() {
            tracing::debug!(
                "the fed graphics heap's check (LEONIDA_EVENT_MEMORY=check): title memory against what went up, at each flip and at \
                 each list's submission over the ranges its binds read"
            );
        }
        feed.heap = Some(Heap { start, end, card });
        RANGE[0].store(start as u64, Ordering::Release);
        RANGE[1].store(end as u64, Ordering::Release);
        drop(feed);
        drop(made);
        let checks = if cfg!(feature = "diagnostics") && crate::event_memory::checking() {
            "title memory is compared with what went up at each flip and at each list's submission \
             (LEONIDA_EVENT_MEMORY=check), the lines of it at info; nothing fetched back, no guards"
        } else if crate::event_memory::checking() {
            "nothing compared (LEONIDA_EVENT_MEMORY=check compares only in a diagnostics build), nothing fetched back, no guards"
        } else {
            "nothing compared, nothing fetched back, no guards"
        };
        tracing::info!(
            "the title's graphics heap {start:#x}+{len:#x}: one buffer in the card's memory, fed from title memory at the \
             title's announcements through the copy queue; {checks}"
        );
        return true;
    }
}

/// The fed heap's copy once its card buffer is made, with no lock: it is made once and never let go (the feed holds it
/// for the run), so what is made on its buffer or answers with it needs no count of its own.
static FED: std::sync::OnceLock<std::sync::Arc<crate::shadow::Shadow>> = std::sync::OnceLock::new();

/// [`FED`], if title memory `[at, at + len)` lies in the fed heap.
pub(crate) fn copy_holding(at: u64, len: u64) -> Option<&'static std::sync::Arc<crate::shadow::Shadow>> {
    if !holds(at, len) {
        return None;
    }
    FED.get()
}

/// The fed heap's card buffer, the title address of its first byte and its bytes, once it is made (the model's
/// `card_buffer`): the buffer of [`FED`]'s copy, placed from the fed part's start (`fed_for`).
pub(crate) fn card_buffer() -> Option<(ID3D12Resource, u64, u64)> {
    let fed = FED.get()?;
    let (start, len) = fed.span();
    Some((fed.card_buffer().clone(), start, len))
}

/// Whether title memory `[at, at + len)` lies in the fed heap (two loads).
pub(crate) fn holds(at: u64, len: u64) -> bool {
    let end = RANGE[1].load(Ordering::Acquire);
    end != 0 && at >= RANGE[0].load(Ordering::Acquire) && at.saturating_add(len) <= end
}

const OUTSIDE_INLINE: usize = 4;

/// Stack-first storage for the disjoint pieces returned by [`outside`].
/// `cards_own` holds only frame heaps 4 and 5 (typically 2–4 ranges), so
/// an announcement heap-allocates under `FEED` only when it is cut into more
/// than four pieces (it spans four or more of those ranges).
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
    // Whether this announcement is counted among those refused in part.
    let mut refused = false;
    loop {
        let mut feed = feed();
        let held = std::time::Instant::now();
        let Some(heap) = &feed.heap else {
            drop(feed);
            drop(made);
            count(DROPPED, 1);
            count(DROPPED + 1, len as u64);
            return;
        };
        let (start, from, to) = (heap.start, at.max(heap.start), end.min(heap.end));
        // The range that wants upload memory, and where it begins.
        let mut wanted: Option<(Want, usize)> = None;
        if from < to {
            let pieces = outside(from, to, &feed.cards_own);
            let mut kept = 0;
            for (a, b) in pieces {
                match feed.queue(start, a, b, &mut made) {
                    Ok(()) => {
                        kept += b - a;
                        count(2 * event as usize, 1);
                        count(2 * event as usize + 1, (b - a) as u64);
                        // With the check: the differing runs this covers are stated.
                        #[cfg(feature = "diagnostics")]
                        if let Feed { follow, model: Some(model), .. } = &mut *feed {
                            follow.stated(a, b, model, start);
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
        count(HELD_US, held.elapsed().as_micros() as u64);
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
    // Textures of the title's events (`crate::texevents`) there: what the card wrote through a view of the memory is in
    // title memory only now, so they are counted and uploaded again (the model tells this at its one point of our writes,
    // `watch::our_write`; ours has this one for all of them).
    if crate::event_memory::on() {
        crate::texevents::ours(at, len);
    }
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
    feed().cards_own = joined;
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
    if check_on() && on() {
        check();
        let flips = FLIPS.fetch_add(1, Ordering::Relaxed) + 1;
        feed().follow.flipped(flips);
    }
}

/// The check's counts since the last report: flips checked, bytes that
/// differed, the 4 KiB pages they lay in, and of the bytes those in the
/// card's own ranges and those in ranges a list's binds read since the
/// flip before ([`CROSS`]).
#[cfg(feature = "diagnostics")]
static CHECKED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// At a flip, with the check: title memory over the heap's range but the
/// transient pool against the model, under the feed's lock (no announcement
/// changes either meanwhile). One line when something differs: the bytes,
/// the 4 KiB pages they lie in, those in the card's own ranges, and the
/// first sixteen differing bytes with what went up and what is there now.
#[cfg(feature = "diagnostics")]
fn check() {
    const CHUNK: usize = 1 << 20;
    let mut guard = feed();
    // The ranges lists read since the flip before: this flip's differences are crossed with them, and they start anew.
    let mut reads = std::mem::take(&mut guard.read_since);
    merge(&mut reads);
    let feed = &*guard;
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
    // Of them, the bytes in ranges lists read.
    let mut by_part_read = vec![0u64; feed.regions.len() + 1];
    let read = |at: usize| {
        let i = reads.partition_point(|&(_, b)| b <= at);
        reads.get(i).is_some_and(|&(a, _)| a <= at)
    };
    let own = |at: usize| {
        let i = feed.cards_own.partition_point(|&(_, b)| b <= at);
        feed.cards_own.get(i).is_some_and(|&(a, _)| a <= at)
    };
    let mut now = vec![0u8; CHUNK];
    let (mut bytes, mut pages, mut in_own, mut in_read, mut unread) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut last_page = usize::MAX;
    // The first differing bytes: the address, what went up, what title
    // memory holds.
    let mut first: Vec<(usize, u8, u8)> = Vec::new();
    for (a, b) in outside(heap.start, heap.end, &skip) {
        let mut at = a;
        while at < b {
            let n = (b - at).min(CHUNK);
            let now = &mut now[..n];
            if !crate::host::read_into(at as *const u8, now) {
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
                    if read(address) {
                        in_read += 1;
                        by_part_read[part.unwrap_or(feed.regions.len())] += 1;
                    }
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
    // By part, the bytes that differ and of them those a list read.
    let crossed: Vec<(&'static str, u64, u64)> = by_part
        .iter()
        .zip(&by_part_read)
        .enumerate()
        .filter(|(_, (n, _))| **n > 0)
        .map(|(i, (n, r))| (feed.regions.get(i).map_or("elsewhere in the heap", |r| r.name), *n, *r))
        .collect();
    drop(guard);
    for (c, v) in CHECKED.iter().zip([1, bytes, pages, in_own, in_read]) {
        c.fetch_add(v, Ordering::Relaxed);
    }
    {
        let mut cross = CROSS.lock().unwrap_or_else(|e| e.into_inner());
        for (part, differing, read) in crossed {
            match cross.iter_mut().find(|(p, _)| *p == part) {
                Some((_, n)) => (n[0], n[1]) = (n[0] + differing, n[1] + read),
                None => cross.push((part, [differing, read])),
            }
        }
    }
    static FLIP_LINE: AtomicU64 = AtomicU64::new(0);
    if (bytes > 0 || unread > 0) && check_line_due(&FLIP_LINE) {
        let first: Vec<String> = first.iter().map(|(a, went, is)| format!("{a:#x} {went:02x}>{is:02x}")).collect();
        check_line!(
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
/// ask of a host copy for a range, `HostList::defer_refresh`), each once,
/// compared with the model at the list's submission ([`Reads::check`]).
/// Cut to the heap's range. Asks of more than [`reads::WIDEST`] bytes (a
/// view of a pool, a frame heap or the heap itself that its stage reads a
/// part of by an index: most of it is other lists' memory, some still
/// being written) are left out, counted.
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

/// The reads' counts since the last report: lists whose reads were
/// compared; ranges compared and their bytes; ranges that differed, their
/// differing bytes, and of the ranges those in the transient pool; ranges
/// cut for the card's own memory; ranges that could not be read; asks left
/// out for their width.
#[cfg(feature = "diagnostics")]
static READS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
#[cfg(feature = "diagnostics")]
mod reads {
    pub(super) const LISTS: usize = 0;
    pub(super) const RANGES: usize = 1;
    pub(super) const BYTES: usize = 2;
    pub(super) const DIFFER: usize = 3;
    pub(super) const DIFFER_BYTES: usize = 4;
    pub(super) const DIFFER_TRANSIENT: usize = 5;
    pub(super) const OWN: usize = 6;
    pub(super) const UNREAD: usize = 7;
    pub(super) const WIDE: usize = 8;
    /// The bytes of the widest ask compared.
    pub(super) const WIDEST: u64 = 1 << 20;
    /// The parts the reports name, the most differing bytes first.
    pub(super) const PARTS_SAID: usize = 16;
}

/// The list being submitted, for the check ([`Reads::check`]): its
/// submission's number, and [`FLIPS`] when its binds were recorded.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
struct Sent {
    number: u64,
    recorded: u64,
    /// The title queue the submission is made to (`usize::MAX`: not known), and whether it is a part a queue held and
    /// released.
    queue: usize,
    held: bool,
}

/// Where a range lies: the heap's part, and whether the list was submitted
/// after a flip that followed the recording of its binds.
#[cfg(feature = "diagnostics")]
type ReaderKey = (&'static str, bool);

/// The ranges lists read and what they found since the last report, by
/// [`ReaderKey`]: ranges compared and their bytes, ranges that differed
/// and their differing bytes.
/// A reader of a range: who asked (the bind's kind and the program), the heap's part, the title queue, whether the list
/// was a released part, and whether it was submitted after a flip that followed the recording of its binds.
#[cfg(feature = "diagnostics")]
type ReaderKey2 = (Asker, &'static str, usize, bool, bool);

/// The ranges lists read and what they found since the last report, by reader: ranges compared and their bytes, ranges
/// that differed and their differing bytes.
#[cfg(feature = "diagnostics")]
static READERS: Mutex<Vec<(ReaderKey2, [u64; 4])>> = Mutex::new(Vec::new());

#[cfg(feature = "diagnostics")]
static READS_BY: Mutex<Vec<(ReaderKey, [u64; 4])>> = Mutex::new(Vec::new());

/// The bytes that differed at flips since the last report, by the heap's
/// part: all of them, and those inside ranges lists' binds read since the
/// flip before.
#[cfg(feature = "diagnostics")]
static CROSS: Mutex<Vec<(&'static str, [u64; 2])>> = Mutex::new(Vec::new());

/// The ranges `v`, sorted and joined where they touch or overlap.
#[cfg(feature = "diagnostics")]
fn merge(v: &mut Vec<(usize, usize)>) {
    v.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::with_capacity(v.len());
    for &(a, b) in v.iter() {
        match joined.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => joined.push((a, b)),
        }
    }
    *v = joined;
}

#[cfg(feature = "diagnostics")]
impl Reads {
    /// A bind asks for `len` bytes at title address `address` (cut to the
    /// fed heap's range: what lies outside it is not noted).
    pub(crate) fn note(&mut self, address: u64, len: u64, ask: crate::askwhy::Ask) {
        let (start, end) = (RANGE[0].load(Ordering::Acquire), RANGE[1].load(Ordering::Acquire));
        let stop = address.saturating_add(len);
        if end == 0 || address >= end || stop <= start {
            return;
        }
        let (address, stop) = (address.max(start), stop.min(end));
        let len = stop - address;
        if len > reads::WIDEST {
            READS[reads::WIDE].fetch_add(1, Ordering::Relaxed);
            return;
        }
        if self.seen.insert((address, len)) {
            if self.ranges.is_empty() {
                self.recorded = FLIPS.load(Ordering::Relaxed);
            }
            self.ranges.push((address, len, (ask.who_words(), PROGRAM.get())));
        }
    }

    /// At the list's submission number `number`, before the copies queued
    /// are sent: each range's bytes in title memory against the model.
    pub(crate) fn check(&mut self, number: u64) {
        if !self.ranges.is_empty() {
            READS[reads::LISTS].fetch_add(1, Ordering::Relaxed);
            let (queue, held) = SUBMITTING.get();
            compare(&self.ranges, Sent { number, recorded: self.recorded, queue, held });
        }
        self.ranges.clear();
        self.seen.clear();
    }
}

/// Differing bytes less than this far apart are one run.
#[cfg(feature = "diagnostics")]
const RUN_GAP: usize = 16;
/// The runs of a differing range followed, at most: its first.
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

/// The differing bytes of `now` against `went` (equal lengths): their
/// count, and their first [`RUNS`] runs as offsets `[from, to)` (bytes
/// under [`RUN_GAP`] apart are one run).
#[cfg(feature = "diagnostics")]
fn runs_of(now: &[u8], went: &[u8]) -> (u64, Vec<(usize, usize)>) {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let (mut differing, mut end, mut kept) = (0u64, None::<usize>, false);
    for i in (0..now.len().min(went.len())).filter(|&i| now[i] != went[i]) {
        differing += 1;
        if end.is_some_and(|e| i < e + RUN_GAP) {
            if let Some(run) = runs.last_mut().filter(|_| kept) {
                run.1 = i + 1;
            }
        } else {
            kept = runs.len() < RUNS;
            if kept {
                runs.push((i, i + 1));
            }
        }
        end = Some(i + 1);
    }
    (differing, runs)
}

/// An announcement ([`written`]) that covered the first byte of a run of
/// differing bytes after the list's submission.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
struct Stated {
    /// Whether the list's flight had landed (`crate::host::finished_submission`).
    landed: bool,
    /// Flips between the submission and the announcement.
    flips: u64,
    /// Whether the announcement carried, from the run's start, the bytes
    /// title memory held at the submission: the bytes the list was sent
    /// beside are the ones the title stated final then.
    same: bool,
}

/// A run of differing bytes of a followed range: its first byte in title
/// memory, the first [`SAMPLE`] bytes from there at the submission (`n` of
/// them), and the first announcement that covered it.
#[cfg(feature = "diagnostics")]
struct Run {
    from: usize,
    now: [u8; SAMPLE],
    n: u8,
    stated: Option<Stated>,
}

/// A differing range of a list's reads, followed from the list's
/// submission until each of its runs is stated or [`FOLLOW_FLIPS`] flips
/// have passed.
#[cfg(feature = "diagnostics")]
struct Followed {
    /// The heap's part it lies in.
    part: &'static str,
    sent: Sent,
    /// [`FLIPS`] at the submission.
    flip: u64,
    runs: Vec<Run>,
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

/// The ranges settled since the last report, by the heap's part and
/// whether the list was submitted after a flip that followed its recording
/// ([`outcome`]); and the differing ranges not followed ([`FOLLOW_MOST`]).
#[cfg(feature = "diagnostics")]
static SETTLED: Mutex<Vec<(ReaderKey, [u64; OUTCOMES])>> = Mutex::new(Vec::new());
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
}

#[cfg(feature = "diagnostics")]
impl Follow {
    const fn new() -> Follow {
        Follow { ranges: Vec::new(), index: Vec::new(), sorted: true }
    }

    /// A differing range `[at, at + now.len())` of a list's reads at its
    /// submission: `runs` its first runs of differing bytes (offsets from
    /// `at`), `now` title memory over it. False, counted, if [`FOLLOW_MOST`]
    /// are followed already.
    fn add(&mut self, at: usize, now: &[u8], part: &'static str, sent: Sent, runs: &[(usize, usize)]) -> bool {
        if self.ranges.len() >= FOLLOW_MOST {
            UNFOLLOWED.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let place = self.ranges.len() as u32;
        let index = &mut self.index;
        let runs = runs
            .iter()
            .enumerate()
            .map(|(k, &(from, _))| {
                let n = SAMPLE.min(now.len() - from);
                let mut sample = [0; SAMPLE];
                sample[..n].copy_from_slice(&now[from..from + n]);
                index.push((at + from, place, k as u8));
                Run { from: at + from, now: sample, n: n as u8, stated: None }
            })
            .collect();
        self.sorted = false;
        self.ranges.push(Followed { part, sent, flip: FLIPS.load(Ordering::Relaxed), runs });
        true
    }

    /// An announcement of `[from, to)` was queued, its bytes now in `model`
    /// (the heap's from `start`): each followed run whose first byte it
    /// covers and that nothing stated yet is stated by it.
    fn stated(&mut self, from: usize, to: usize, model: &[u8], start: usize) {
        if self.index.is_empty() {
            return;
        }
        if !self.sorted {
            self.index.sort_unstable_by_key(|r| r.0);
            self.sorted = true;
        }
        let Follow { ranges, index, .. } = self;
        let (flips, finished) = (FLIPS.load(Ordering::Relaxed), crate::host::finished_submission());
        let first = index.partition_point(|r| r.0 < from);
        for &(at, place, k) in index[first..].iter().take_while(|r| r.0 < to) {
            let range = &mut ranges[place as usize];
            let run = &mut range.runs[usize::from(k)];
            if run.stated.is_some() {
                continue;
            }
            let n = usize::from(run.n).min(to - at);
            run.stated = Some(Stated {
                landed: finished >= range.sent.number,
                flips: flips.saturating_sub(range.flip),
                same: model[at - start..at - start + n] == run.now[..n],
            });
        }
    }

    /// Flip `now` ([`FLIPS`]): the ranges whose runs are all stated, or
    /// whose [`FOLLOW_FLIPS`] flips have passed, are settled and counted.
    fn flipped(&mut self, now: u64) {
        let before = self.ranges.len();
        let mut settled = SETTLED.lock().unwrap_or_else(|e| e.into_inner());
        self.ranges.retain(|r| {
            if now < r.flip + FOLLOW_FLIPS && r.runs.iter().any(|run| run.stated.is_none()) {
                return true;
            }
            let key = (r.part, r.flip > r.sent.recorded);
            let at = match settled.iter().position(|(k, _)| *k == key) {
                Some(at) => at,
                None => {
                    settled.push((key, [0; OUTCOMES]));
                    settled.len() - 1
                }
            };
            settled[at].1[outcome(r.runs.first().and_then(|run| run.stated))] += 1;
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
    }
}

/// The ranges a list being submitted reads in the fed heap (the first
/// address and the bytes), outside the card's own: title memory now
/// against the model, under the feed's lock (every announcement so far is
/// in the model, and its copy goes ahead of the submission). Each range is
/// counted by its part ([`READS_BY`]) and remembered for the next flip's
/// differences ([`CROSS`]); one that differs is followed ([`Follow`]).
#[cfg(feature = "diagnostics")]
fn compare(ranges: &[(u64, u64, Asker)], sent: Sent) {
    let add = |at: usize, n: u64| {
        READS[at].fetch_add(n, Ordering::Relaxed);
    };
    let mut feed = feed();
    let Feed { heap, model, follow, cards_own, regions, read_since, .. } = &mut *feed;
    let (Some(heap), Some(model)) = (heap.as_ref(), model.as_ref()) else { return };
    let transient = (TRANSIENT[0].load(Ordering::Relaxed) as usize, TRANSIENT[1].load(Ordering::Relaxed) as usize);
    let late = FLIPS.load(Ordering::Relaxed).saturating_sub(sent.recorded) > 0;
    let mut now: Vec<u8> = Vec::new();
    let mut tally: Vec<(ReaderKey, [u64; 4])> = Vec::new();
    let mut readers: Vec<(ReaderKey2, [u64; 4])> = Vec::new();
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
            if !crate::host::read_into(a as *const u8, &mut now) {
                add(reads::UNREAD, 1);
                continue;
            }
            add(reads::RANGES, 1);
            add(reads::BYTES, (b - a) as u64);
            read_since.push((a, b));
            if read_since.len() > 4096 && read_since.len().is_power_of_two() {
                merge(read_since);
            }
            let in_transient = (transient.0..transient.1).contains(&a);
            let part = if in_transient {
                "the transient pool"
            } else {
                regions.iter().find(|r| (r.from..r.to).contains(&a)).map_or("elsewhere in the heap", |r| r.name)
            };
            let went = &model[a - heap.start..b - heap.start];
            let (differing, runs) = if now.as_slice() == went { (0, Vec::new()) } else { runs_of(&now, went) };
            let counts = [1, (b - a) as u64, u64::from(differing > 0), differing];
            match tally.iter_mut().find(|(k, _)| *k == (part, late)) {
                Some((_, n)) => n.iter_mut().zip(counts).for_each(|(n, c)| *n += c),
                None => tally.push(((part, late), counts)),
            }
            let reader: ReaderKey2 = (asker, part, sent.queue, sent.held, late);
            match readers.iter_mut().find(|(k, _)| *k == reader) {
                Some((_, n)) => n.iter_mut().zip(counts).for_each(|(n, c)| *n += c),
                None => readers.push((reader, counts)),
            }
            if differing == 0 {
                continue;
            }
            add(reads::DIFFER, 1);
            add(reads::DIFFER_BYTES, differing);
            add(reads::DIFFER_TRANSIENT, u64::from(in_transient));
            follow.add(a, &now, part, sent, &runs);
        }
    }
    drop(feed);
    let mut by = READS_BY.lock().unwrap_or_else(|e| e.into_inner());
    for (key, counts) in tally {
        match by.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => n.iter_mut().zip(counts).for_each(|(n, c)| *n += c),
            None => by.push((key, counts)),
        }
    }
    let mut by = READERS.lock().unwrap_or_else(|e| e.into_inner());
    for (key, counts) in readers {
        match by.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => n.iter_mut().zip(counts).for_each(|(n, c)| *n += c),
            None => by.push((key, counts)),
        }
    }
}

/// The parts of a tally in words, the most differing bytes first, the
/// parts beyond [`reads::PARTS_SAID`] added up: `word` says what one is,
/// `others` what the rest of them are (their number and their sums).
#[cfg(feature = "diagnostics")]
fn said<K, const N: usize>(
    mut tally: Vec<(K, [u64; N])>,
    by: usize,
    word: impl Fn(&K, &[u64; N]) -> String,
    others: impl Fn(usize, &[u64; N]) -> String,
) -> String {
    tally.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(n[by]));
    let (named, rest) = tally.split_at(tally.len().min(reads::PARTS_SAID));
    let mut said: Vec<String> = named.iter().map(|(k, n)| word(k, n)).collect();
    if !rest.is_empty() {
        let mut sums = [0u64; N];
        for (_, n) in rest {
            sums.iter_mut().zip(n).for_each(|(s, n)| *s += n);
        }
        said.push(others(rest.len(), &sums));
    }
    said.join(", ")
}

/// The diagnostics report's lines of the check ([`CHECKED`], [`READS`],
/// [`CROSS`], [`SETTLED`]), per frame; counters and names of the heap's
/// parts, no address.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    if !check_on() {
        return;
    }
    let [flips, bytes, pages, own, read] = CHECKED.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    let r = READS.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    static REPORT_LINE: AtomicU64 = AtomicU64::new(0);
    if !check_line_due(&REPORT_LINE) {
        return;
    }
    check_line!(
        "the fed graphics heap's check per frame: {flips:.2} flips checked, {bytes:.0} bytes of title memory differing \
         from what went up, in {pages:.1} pages of 4 KiB, {own:.0} of the bytes in the card's own ranges, {read:.0} of \
         them in ranges a list's binds read since the flip before"
    );
    let by = std::mem::take(&mut *READS_BY.lock().unwrap_or_else(|e| e.into_inner()));
    let parts = said(by, 3, |&(part, late), n| {
        format!(
            "{part}{}: {} ranges ({:.2} MB) compared, {} differing ({} bytes)",
            if late { ", lists submitted after a flip since their recording" } else { "" },
            n[0],
            n[1] as f64 / 1e6,
            n[2],
            n[3]
        )
    },
        |count, n| format!("{count} other parts: {} ranges ({:.2} MB) compared, {} differing ({} bytes)", n[0], n[1] as f64 / 1e6, n[2], n[3]),
    );
    check_line!(
        "the fed graphics heap's reads at lists' submissions per frame: {:.1} lists with binds in the heap, {:.1} ranges \
         ({:.2} MB) compared with what went up, {:.2} differing ({:.1} bytes), {:.2} of them in the transient pool; not \
         compared: {:.1} asks wider than {} bytes, {:.2} ranges cut for the card's own memory, {:.2} not readable; since \
         the last line, by part (ranges, not per frame): [{parts}]",
        r[reads::LISTS],
        r[reads::RANGES],
        r[reads::BYTES] / 1e6,
        r[reads::DIFFER],
        r[reads::DIFFER_BYTES],
        r[reads::DIFFER_TRANSIENT],
        r[reads::WIDE],
        reads::WIDEST,
        r[reads::OWN],
        r[reads::UNREAD],
    );
    let readers = std::mem::take(&mut *READERS.lock().unwrap_or_else(|e| e.into_inner()));
    let readers = said(
        readers,
        3,
        |&((kind, program), part, queue, held, late), n| {
            format!(
                "{kind}, {}, {part}, {}{}{}: {} ranges ({:.2} MB) compared, {} differing ({} bytes)",
                program_words(program),
                if queue == usize::MAX { "queue not known".to_owned() } else { format!("title queue {queue:#x}") },
                if held { ", a part a queue held and released" } else { "" },
                if late { ", submitted after a flip since the recording" } else { "" },
                n[0],
                n[1] as f64 / 1e6,
                n[2],
                n[3]
            )
        },
        |count, n| format!("{count} other readers: {} ranges ({:.2} MB) compared, {} differing ({} bytes)", n[0], n[1] as f64 / 1e6, n[2], n[3]),
    );
    check_line!(
        "the fed graphics heap's reads at lists' submissions since the last line (ranges, not per frame), by reader: [{readers}]"
    );
    let crossed = std::mem::take(&mut *CROSS.lock().unwrap_or_else(|e| e.into_inner()));
    let crossed = said(
        crossed,
        1,
        |part, n| format!("{part}: {} differing, {} of them read by a list since the flip before", n[0], n[1]),
        |count, n| format!("{count} other parts: {} differing, {} of them read by a list since the flip before", n[0], n[1]),
    );
    check_line!(
        "the fed graphics heap's bytes differing at flips and read by a list since the flip before, since the last line \
         (not per frame), by part: [{crossed}]"
    );
    let settled = std::mem::take(&mut *SETTLED.lock().unwrap_or_else(|e| e.into_inner()));
    let settled: Vec<String> = settled
        .iter()
        .map(|&((part, late), n)| {
            format!(
                "{part}, lists submitted {}: before their flights landed {}/{}, after and before the next flip {}/{}, by \
                 flip {FOLLOW_FLIPS} {}/{}, not stated {}",
                if late { "after a flip since their recording" } else { "in the frame they were recorded in" },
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
    check_line!(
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
    let c: [u64; 2 * EVENTS + 6] = std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::Relaxed));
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
    static FRAME_LINE: AtomicU64 = AtomicU64::new(0);
    if !check_line_due(&FRAME_LINE) {
        return;
    }
    check_line!(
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
        n(c[HELD_US]),
        n(c[FAULTED]),
    );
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

/// Counts how the copies of one send lie in the card buffer ([`LIE`]), for
/// what fewer and larger copies could be: copies that touch are one copy
/// if their upload pieces touch as well; copies with a gap between are one
/// only by a copy that writes the gap too. The copies are those the feed
/// queued after its join ([`Feed::push_queued`]): adjacent pieces it joined
/// are one copy here, so "at it, with their upload pieces touching too"
/// counts only the pairs it could not join (another copy was queued between
/// them).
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
        "the fed graphics heap's copies by where they lie (LEONIDA_EVENT_MEMORY), per frame: {:.1} sends of {:.1} copies; sorted by where they go in their send, each against the furthest byte those before it reach: {:.1} begin          before it, {:.1} at it ({:.1} of them with their upload pieces touching too), {:.1} within {LIE_NEAR} bytes          behind it ({:.0} bytes between), {:.1} within {LIE_CLOSE} ({:.1} KB between), {:.1} further; the first of          each send and those further make {:.1} blocks",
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

/// Whether copies wait for a submission ([`take_for_send`]).
pub(crate) fn queued() -> bool {
    QUEUED.load(Ordering::Acquire)
}

// --- Mandy: the card buffer, its placement and its sending, on this layer's host (`docs/event-memory-gaps.md`). ---

/// The card buffer: one default heap over the fed part of the title's graphics heap, and one buffer over all of
/// it. Title buffers and windows in the fed part are placed in the same heap at the same offsets ([`place_for`]).
pub(crate) struct Card {
    heap: ID3D12Heap,
    buffer: ID3D12Resource,
    start: usize,
    end: usize,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Card {}
// SAFETY: as above.
unsafe impl Sync for Card {}

/// The fed part `[start, end)` of the heap, noted at its reservation ([`reserved`]); 0, 0 before.
static PART: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The card buffer, made once at the first placement.
static CARD: OnceLock<Result<Card, String>> = OnceLock::new();

/// The title reserved `size` bytes at `at` with allocation type `kind` in its 32-bit space: with
/// `LEONIDA_EVENT_MEMORY`, if it is the known graphics heap, its part after the prefix is the part to feed.
pub(crate) fn reserved(kind: u32, at: usize, size: usize) {
    if !crate::event_memory::on() || !crate::heap_twin::is_the_heap(kind, size) || size <= crate::heap_twin::PREFIX {
        return;
    }
    if crate::heap_twin::asked() {
        tracing::warn!("LEONIDA_EVENT_MEMORY: the graphics heap is not fed, LEONIDA_HEAP_TWIN keeps it; the two exclude each other");
        return;
    }
    let (start, end) = ((at + crate::heap_twin::PREFIX) as u64, (at + size) as u64);
    PART[0].store(start, Ordering::Release);
    PART[1].store(end, Ordering::Release);
    tracing::info!(
        at = format_args!("{at:#x}"),
        fed = format_args!("{start:#x}..{end:#x}"),
        "the title's graphics heap: its part to be fed by the title's announcements is noted (LEONIDA_EVENT_MEMORY)"
    );
}

/// Whether the fed part is known and the feed may take it.
fn taking() -> bool {
    PART[1].load(Ordering::Acquire) != 0 && HOOKED.load(Ordering::Relaxed) && !NOT_FED.load(Ordering::Acquire)
}

fn make_card(host: &crate::host::Host) -> Result<Card, String> {
    let (start, end) = (PART[0].load(Ordering::Acquire), PART[1].load(Ordering::Acquire));
    if end <= start {
        return Err("no heap".into());
    }
    let len = end - start;
    // One default heap in its own pool of the memory account (`crate::hostmem::Pool::FedHeap`), the buffer over all of it
    // from `shadow::LEAD` up (the model's `fed_copy`: the lines below are for buffers on another element grid,
    // `Shadow::on_element`).
    let (buffer, heap) = host
        .uav_buffer_in_heap(crate::hostmem::Pool::FedHeap, len, crate::shadow::LEAD)
        .ok_or_else(|| format!("no default heap of {} MB with a buffer over it", len >> 20))?;
    crate::host::name(&buffer, || format!("fed graphics heap {start:#x}+{len:#x}"));
    Ok(Card { heap, buffer, start: start as usize, end: end as usize })
}

/// The card buffer, made (and filled whole from title memory, [`fill`]) at the first ask.
fn card(host: &crate::host::Host) -> Result<&'static Card, &'static str> {
    let card = CARD.get_or_init(|| make_card(host)).as_ref().map_err(String::as_str)?;
    if !made() && !fill(card) && !made() {
        return Err("no upload memory for its first fill");
    }
    Ok(card)
}

/// Where title memory `[start, start + len)` lies in the card buffer: its offset from the buffer's first byte, if the
/// whole of it lies in the fed part `[part_start, part_end)` (rounded out to 64 KiB, as the heap is placed).
fn offset_in(start: u64, len: u64, part_start: u64, part_end: u64) -> Option<u64> {
    const K64: u64 = 64 << 10;
    let (at, end) = (start & !(K64 - 1), (start + len.max(1)).next_multiple_of(K64));
    (at >= part_start && end <= part_end).then(|| start - part_start)
}

/// Title memory `[start, start + len)` placed in the card buffer, if it lies in the fed part and the feed takes it
/// ([`feeding`]); `None` leaves the caller to do what it did before (`crate::port::place_for`). Every title buffer
/// and window in the heap is the one card buffer, as the buffer objects' are (`crate::objfeed::place_for`), at its
/// offset: no buffer of its own placed over the same memory, so no aliasing between the buffers of one heap and no
/// barrier for it after the copies.
pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<crate::inplace::Placed> {
    if !crate::event_memory::on() || !taking() {
        return None;
    }
    let (part_start, part_end) = (PART[0].load(Ordering::Acquire), PART[1].load(Ordering::Acquire));
    let Some(bias) = offset_in(start, len, part_start, part_end) else {
        if start < part_end && start + len > part_start {
            beside(start, len);
        }
        return None;
    };
    if !feeding(start, len) {
        return None;
    }
    let host = crate::host::host()?;
    match card(host) {
        Ok(c) => {
            // SAFETY: a live buffer.
            let gpu = unsafe { c.buffer.GetGPUVirtualAddress() } + bias;
            crate::inplace::counted(window, len);
            Some(crate::inplace::Placed { buffer: c.buffer.clone(), heap: c.heap.clone(), gpu, bias, card_side: true })
        }
        Err(why) => {
            refused(start, len, why);
            None
        }
    }
}

/// For a test: the range the feed holds set to `[start, end)` until the guard is dropped, then none; one test at a time
/// (the range is the process's).
#[cfg(test)]
pub(crate) struct RangeForTest(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(test)]
impl RangeForTest {
    pub(crate) fn new(start: u64, end: u64) -> RangeForTest {
        static HELD: Mutex<()> = Mutex::new(());
        let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        RANGE[0].store(start, Ordering::Release);
        RANGE[1].store(end, Ordering::Release);
        RangeForTest(held)
    }
}

#[cfg(test)]
impl Drop for RangeForTest {
    fn drop(&mut self) {
        RANGE[1].store(0, Ordering::Release);
        RANGE[0].store(0, Ordering::Release);
    }
}

/// For a test: the fed heap's copy ([`FED`]), made as [`fed_for`] makes it over title memory `[start, start + len)`
/// (`len` on 64 KiB) with a card buffer of the test's, in the shape of a run's ([`make_card`]: `crate::shadow::LEAD` up
/// a heap of its own, whose lines below it hold the buffers `crate::shadow::Shadow::on_element` places), unless a test of
/// the run made it first (it is made once); and the range the feed holds set to its span until the guard is dropped.
#[cfg(test)]
pub(crate) fn fed_for_test(start: u64, len: u64) -> Option<(&'static std::sync::Arc<crate::shadow::Shadow>, RangeForTest)> {
    let host = crate::host::host()?;
    let fed = match FED.get() {
        Some(fed) => fed,
        None => {
            let lead = crate::shadow::LEAD;
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: lead + len,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Alignment: 0,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: plain creation.
            unsafe { host.device.CreateHeap(&desc, &mut heap) }.ok()?;
            let heap = heap?;
            let buffer = host.owned_title_buffer(len, Some((&heap, lead)))?;
            // SAFETY: a live buffer.
            let gpu = unsafe { buffer.GetGPUVirtualAddress() };
            let placed = crate::inplace::Placed { buffer, heap, gpu, bias: 0, card_side: true };
            let _ = FED.set(std::sync::Arc::new(crate::shadow::Shadow::fed_copy(placed, start, len)));
            FED.get()?
        }
    };
    let (from, bytes) = fed.span();
    Some((fed, RangeForTest::new(from, from + bytes)))
}

/// For a test alone in its process with the event memory on (`crate::shadow::alone`): title memory of the test's,
/// `len` bytes on 64 KiB (`len` a multiple of 64 KiB, kept for the run), made the fed heap by [`fed_over`]. The memory's
/// start and the copy; `None` without a host GPU.
#[cfg(test)]
pub(crate) fn fed_alone(len: u64, fill: impl FnOnce(&mut [u8])) -> Option<(u64, std::sync::Arc<crate::shadow::Shadow>)> {
    const K64: u64 = 64 << 10;
    crate::host::host()?;
    let memory: &'static mut [u8] = vec![0u8; (len + K64) as usize].leak();
    let skip = ((memory.as_ptr() as u64).next_multiple_of(K64) - memory.as_ptr() as u64) as usize;
    fed_over(&mut memory[skip..skip + len as usize], fill)
}

/// For a test alone in its process with the event memory on (`crate::shadow::alone`): `title`, memory of the test's
/// on 64 KiB (its bytes a multiple of 64 KiB, kept for the run), filled by `fill`, made the fed part as [`reserved`]
/// makes the title's heap's, shown by the runtime's views as a run's heap is (`crate::titleviews::mapped`, which
/// [`feeding`] asks), the hooks said in ([`hooked`]), one title buffer registered over all of it (the heap's own, as the
/// title's) and its copy asked for: the fed heap's one copy, made by [`fed_for`] as in a run ([`make_card`]:
/// `crate::shadow::LEAD` up a heap of its own; its first fill queued from title memory, sent with the next submission).
/// The memory's start and the copy; `None` without a host GPU.
#[cfg(test)]
pub(crate) fn fed_over(
    title: &'static mut [u8],
    fill: impl FnOnce(&mut [u8]),
) -> Option<(u64, std::sync::Arc<crate::shadow::Shadow>)> {
    let (start, fed) = part_over(title, fill, true)?;
    assert!(fed.fed() && fed.has_grids(), "the fed heap's copy");
    Some((start, fed))
}

/// For a test alone in its process with the event memory on: as [`fed_alone`], but no view of the runtime's shows the
/// memory (`crate::titleviews`), so the heap is not fed ([`feeding`]: the model's condition) and the title buffer over
/// it gets a copy of its own, as other title memory. The memory's start and that copy; `None` without a host GPU.
#[cfg(test)]
pub(crate) fn unfed_alone(len: u64) -> Option<(u64, std::sync::Arc<crate::shadow::Shadow>)> {
    const K64: u64 = 64 << 10;
    crate::host::host()?;
    let memory: &'static mut [u8] = vec![0u8; (len + K64) as usize].leak();
    let skip = ((memory.as_ptr() as u64).next_multiple_of(K64) - memory.as_ptr() as u64) as usize;
    let (start, copy) = part_over(&mut memory[skip..skip + len as usize], |_| (), false)?;
    assert!(!copy.fed() && !copy.has_grids(), "a copy of its own, not the fed heap's");
    Some((start, copy))
}

/// [`fed_over`]'s making, the memory shown by the runtime's views or not (`shown`); the copy the title buffer over it
/// finds.
#[cfg(test)]
fn part_over(
    title: &'static mut [u8],
    fill: impl FnOnce(&mut [u8]),
    shown: bool,
) -> Option<(u64, std::sync::Arc<crate::shadow::Shadow>)> {
    const K64: u64 = 64 << 10;
    let (start, len) = (title.as_ptr() as u64, title.len() as u64);
    assert!(crate::event_memory::on(), "a child process with the event memory on");
    assert!(
        start.is_multiple_of(K64) && len.is_multiple_of(K64) && FED.get().is_none(),
        "the fed part on 64 KiB, made once in the process"
    );
    crate::host::host()?;
    fill(title);
    if shown {
        // One view of a section of the test's (its handle a number no section of the runtime's has here).
        crate::titleviews::mapped(start as usize, len as usize, 0x7e57_0001, 0);
    }
    PART[0].store(start, Ordering::Release);
    PART[1].store(start + len, Ordering::Release);
    hooked();
    crate::shadow::register(start as usize, start, len);
    // (With a host GPU a copy is made: a `None` here is a fault of the test's, not a reason to skip it.)
    let copy = crate::shadow::find(start, len).expect("a copy found by the title buffer over the fed part");
    Some((start, copy))
}

/// Held while the heap's one copy is made ([`fed_for`]): two threads would each make a card buffer of the heap's size.
static MAKING: Mutex<()> = Mutex::new(());

/// The copy of the fed part of the heap for the title buffer `[start, start + len)` in it: one [`crate::shadow::Shadow`]
/// over all of the card buffer, made at the first ask and the answer of every title buffer in the part, as the model's
/// one copy of the heap. `None` where the heap is not fed or the buffer does not lie in the fed part: the caller does
/// what it did before ([`place_for`]).
///
/// Made under a lock of its own, once: two threads would each make the shadow. The lock is taken inside the table of
/// title buffers' and before the feed's, nothing takes them the other way round.
pub(crate) fn fed_for(start: u64, len: u64) -> Option<std::sync::Arc<crate::shadow::Shadow>> {
    if !crate::event_memory::on() || !taking() {
        return None;
    }
    let (part_start, part_end) = (PART[0].load(Ordering::Acquire), PART[1].load(Ordering::Acquire));
    if offset_in(start, len, part_start, part_end).is_none() {
        if start < part_end && start + len > part_start {
            beside(start, len);
        }
        return None;
    }
    if !feeding(start, len) {
        return None;
    }
    if let Some(fed) = FED.get() {
        return Some(fed.clone());
    }
    let making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(fed) = FED.get() {
        return Some(fed.clone());
    }
    let host = crate::host::host()?;
    match card(host) {
        Ok(c) => {
            // SAFETY: a live buffer.
            let gpu = unsafe { c.buffer.GetGPUVirtualAddress() };
            let whole = (c.end - c.start) as u64;
            crate::inplace::counted(false, whole);
            let placed = crate::inplace::Placed { buffer: c.buffer.clone(), heap: c.heap.clone(), gpu, bias: 0, card_side: true };
            let fed = std::sync::Arc::new(crate::shadow::Shadow::fed_copy(placed, c.start as u64, whole));
            let _ = FED.set(fed.clone());
            Some(fed)
        }
        Err(why) => {
            drop(making);
            refused(start, len, why);
            None
        }
    }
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

/// Diagnostics builds, since the copy queue's last frame line: the fed heap's copies taken by submissions
/// ([`take_for_send`]), and the pieces they hold, one a piece queued: a range of an announcement cut around the card's
/// own ranges, or the first fill (more than the copies where adjacent ones were joined, [`Feed::push_queued`]).
#[cfg(feature = "diagnostics")]
static TAKEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// [`TAKEN`] since the last call (copies, pieces), for the copy queue's frame line (`crate::copy_queue::line`).
#[cfg(feature = "diagnostics")]
pub(crate) fn taken_since() -> [u64; 2] {
    TAKEN.each_ref().map(|c| c.swap(0, Ordering::Relaxed))
}

/// Drains queued fed-heap copies for submission `number` (the staging pieces taken by `number`), so that
/// `Host::small_and_heap_send` can batch them with the other classes' copies in one send to the copy queue
/// (`crate::copy_queue::send`); the submission's queue goes behind them where its lists are sent
/// (`crate::copy_queue::behind`). With the heap's card buffer the copies go into: the copies go in through the heap's
/// one buffer, the only one the title's buffers there are, so no aliasing barrier list for the lists' queue to take
/// first. `None` with nothing queued.
pub(crate) fn take_for_send(number: u64) -> Option<(Vec<Queued>, ID3D12Resource)> {
    let (queued, buffer) = {
        let mut feed = feed();
        QUEUED.store(false, Ordering::Release);
        if feed.queued.is_empty() {
            return None;
        }
        let queued = std::mem::take(&mut feed.queued);
        take_queued_pieces(&queued, |q| (q.arena, q.pieces), |arena| feed.staging.taken(arena, number));
        let heap = feed.heap.as_ref()?;
        (queued, heap.card.buffer.clone())
    };
    #[cfg(feature = "diagnostics")]
    {
        TAKEN[0].fetch_add(queued.len() as u64, Ordering::Relaxed);
        TAKEN[1].fetch_add(queued.iter().map(|q| u64::from(q.pieces)).sum(), Ordering::Relaxed);
    }
    if crate::event_memory::checking() {
        lie(&queued);
    }
    Some((queued, buffer))
}

#[cfg(test)]
mod placing_tests {
    use super::offset_in;

    #[test]
    fn a_title_buffer_in_the_fed_part_is_at_its_offset_in_the_one_card_buffer() {
        let (a, b) = (0x1_0000, 0x9_0000);
        assert_eq!(offset_in(0x1_0000, 0x100, a, b), Some(0));
        assert_eq!(offset_in(0x2_0123, 0x100, a, b), Some(0x1_0123));
        // Its 64 KiB line must lie in the part: the last line is, the one past it is not.
        assert_eq!(offset_in(0x8_ff00, 0x100, a, b), Some(0x7_ff00));
        assert_eq!(offset_in(0x8_ff00, 0x200, a, b), None);
        assert_eq!(offset_in(0xf000, 0x100, a, b), None);
    }
}

/// For a test of the submission's send (`host::texsend`): the copies a feed of its own, made as [`FEED`] is
/// ([`Feed::new`]), queues for title ranges `ranges` (`[from, to)` from `start`, in that order), cut from upload memory
/// `arena`.
#[cfg(test)]
pub(crate) fn queued_for_test(start: usize, ranges: &[(usize, usize)], arena: Made) -> Vec<Queued> {
    let mut feed = Feed::new();
    let mut made = Some(arena);
    for &(from, to) in ranges {
        assert!(feed.queue(start, start + from, start + to, &mut made).is_ok(), "cut from the arena given");
    }
    std::mem::take(&mut feed.queued)
}

#[cfg(test)]
mod staging_tests {
    use super::*;

    /// The feed's upload pieces are cut exactly: two announcements of adjacent ranges, cut one after the other from
    /// one arena, touch in their upload buffer as their places do in the card buffer, whatever their lengths (20 and
    /// 12 bytes here, not multiples of 16), so they are queued as one copy of both pieces, which holds the ranges'
    /// bytes. A range whose place does not follow the copy before it in the card buffer (a byte apart, or before it)
    /// is a copy of its own, though its piece follows in the upload buffer.
    #[test]
    fn adjacent_announcements_are_queued_as_one_copy() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let title: Vec<u8> = (0..=255).collect();
        let start = title.as_ptr() as usize;
        let (arena, data) = crate::staging::tests::warp_arena(&device);
        let mut made = Some(arena);
        let mut feed = Feed::new();
        assert!(feed.queue(start, start + 100, start + 120, &mut made).is_ok(), "cut from the arena made");
        assert!(made.is_none(), "the arena made is the feed's");
        for (from, to) in [(120, 132), (133, 140), (90, 100)] {
            assert!(feed.queue(start, start + from, start + to, &mut made).is_ok(), "cut from the same arena");
        }
        let [a, apart, before] = &feed.queued[..] else { panic!("three copies queued, not {}", feed.queued.len()) };
        assert_eq!((a.at, a.len), (100, 32), "the two adjacent ranges");
        assert_eq!((apart.at, apart.len, apart.offset), (133, 7, a.offset + 32), "a byte apart in the card buffer");
        assert_eq!((before.at, before.len, before.offset), (90, 10, apart.offset + 7), "before it in the card buffer");
        assert_eq!((a.pieces, apart.pieces, before.pieces), (2, 1, 1), "the pieces each copy holds");
        assert!([apart, before].iter().all(|q| q.buffer == a.buffer && q.arena == a.arena), "one arena");
        // SAFETY: the arena's mapping, written by the cuts above and by nothing since.
        let up = unsafe { std::slice::from_raw_parts(data.add(a.offset as usize), 49) };
        assert_eq!(up[..32], title[100..132]);
        assert_eq!(up[32..39], title[133..140]);
        assert_eq!(up[39..], title[90..100]);
    }

    /// The process's feed ([`FEED`]) and flag ([`QUEUED`]) for a test that uses them: emptied, the flag down, when the
    /// test begins and again when it ends (even by a panic), so that no other test of the process finds its heap,
    /// arenas, copies or flag. Every test that queues copies holds the software adapter's turn, so none runs beside it.
    /// What stays is the card a test gave the feed ([`TestFeed::with_a_heap`], leaked: `Heap` holds a `&'static Card`)
    /// and, in diagnostics builds, the takes counted for the copy queue's line (`TAKEN`, read only by that line).
    struct TestFeed;

    impl TestFeed {
        /// The feed and the flag emptied.
        fn empty() -> TestFeed {
            *feed() = Feed::new();
            QUEUED.store(false, Ordering::Release);
            TestFeed
        }

        /// The feed emptied and given a heap whose card buffer is made on the software adapter: the tests never fill
        /// it ([`fill`]), and a submission's take ([`take_for_send`]) answers with the heap's card buffer.
        fn with_a_heap(device: &ID3D12Device) -> TestFeed {
            let reset = TestFeed::empty();
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: 64 << 10,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Alignment: 0,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
            };
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain description that outlives the call.
            unsafe { device.CreateHeap(&desc, &mut heap) }.expect("a heap on the software adapter");
            let buffer =
                crate::copy_queue::tests::warp_buffer(device, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_STATE_COMMON);
            let card = Box::leak(Box::new(Card { heap: heap.expect("a heap"), buffer, start: 0, end: 256 }));
            feed().heap = Some(Heap { start: 0, end: 256, card });
            reset
        }
    }

    impl Drop for TestFeed {
        fn drop(&mut self) {
            *feed() = Feed::new();
            QUEUED.store(false, Ordering::Release);
        }
    }

    /// Each piece a joined copy holds is taken from its arena by the submission that takes the copy
    /// ([`take_for_send`]: `take_queued_pieces`, `Staging::taken` once a piece): an arena filled by four adjacent
    /// pieces, queued as one copy, waits for nothing once a submission took it, and is cut from again, from its first
    /// byte, when the arena after it is full. Taken once for the copy, three of its pieces would wait in it for good:
    /// it would never be cut from again, and every 16 MiB announced would want another arena.
    #[test]
    fn the_pieces_of_a_joined_copy_are_each_taken_so_their_arena_is_cut_from_again() {
        use crate::staging::tests::{ARENA_BYTES, PIECE_MOST, warp_arena};
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let _feed = TestFeed::with_a_heap(&device);
        let (arena, most) = (ARENA_BYTES as usize, PIECE_MOST as usize);
        let title = vec![7u8; arena];
        let start = title.as_ptr() as usize;
        let first = {
            let mut feed = feed();
            let mut made = Some(warp_arena(&device).0);
            for at in (0..arena).step_by(most) {
                assert!(feed.queue(start, start + at, start + at + most, &mut made).is_ok(), "cut from the first arena");
            }
            let [joined] = &feed.queued[..] else { panic!("one copy queued, not {}", feed.queued.len()) };
            assert_eq!((joined.offset, joined.at, joined.len), (0, 0, arena as u64));
            assert_eq!(joined.pieces as usize, arena / most);
            joined.arena
        };
        assert!(first.is_some(), "an arena's piece");
        // A submission takes it (number 0: finished from the start).
        assert!(take_for_send(0).is_some_and(|(queued, _)| queued.len() == 1), "the joined copy is taken");
        let mut feed = feed();
        // A second arena, filled by pieces that are not adjacent (each a copy of its own).
        let mut made = Some(warp_arena(&device).0);
        for _ in 0..arena / most {
            assert!(feed.queue(start, start, start + most, &mut made).is_ok(), "cut from the second arena");
        }
        assert!(made.is_none(), "the second arena is the feed's");
        assert_eq!(feed.queued.len(), arena / most);
        // It is full: the next piece is cut from the first arena again, from its first byte.
        assert!(feed.queue(start, start, start + 1, &mut made).is_ok(), "the first arena is free again");
        let last = feed.queued.last().expect("a copy queued");
        assert_eq!((last.arena, last.offset), (first, 0));
    }

    /// The flag a submission asks first ([`queued`]) is stored when a copy is queued onto an empty queue, and not again
    /// while the queue holds copies, joined or not: one store a batch, not one an announcement. Seen by clearing the
    /// flag behind the feed's back, which nothing else does (a submission clears it with the queue emptied,
    /// [`take_for_send`]).
    #[test]
    fn the_queued_flag_is_stored_only_when_the_queue_turns_non_empty() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let title = [7u8; 256];
        let start = title.as_ptr() as usize;
        let mut made = Some(crate::staging::tests::warp_arena(&device).0);
        let mut feed = Feed::new();
        let mut queue = |feed: &mut Feed, from: usize, to: usize| {
            assert!(feed.queue(start, start + from, start + to, &mut made).is_ok(), "cut from the arena made");
        };
        let _process = TestFeed::empty();
        queue(&mut feed, 0, 10);
        assert!(queued(), "stored with the first copy");
        QUEUED.store(false, Ordering::Release);
        queue(&mut feed, 10, 20);
        queue(&mut feed, 30, 40);
        assert_eq!((feed.queued.len(), queued()), (2, false), "not stored again while the queue holds copies");
        feed.queued.clear();
        queue(&mut feed, 50, 60);
        assert!(queued(), "stored when the queue turns non-empty again");
    }

    /// The flag ([`queued`]) and the queue under threads, on the process's feed: four threads queue copies (a byte
    /// each, every second one after the one before in the title's memory, so some are joined) while another takes
    /// them as a submission does, only when the flag is up (`Host::small_and_heap_send`). Every piece queued is taken,
    /// and the flag is down only with the queue empty. A take that lowered the flag after letting the feed's lock go
    /// could lower it over a copy queued meanwhile, which no later copy raises again (only an empty queue's first copy
    /// does): that copy and those joined to it or queued behind it would never be sent.
    #[test]
    fn under_threads_every_piece_queued_is_taken_and_the_flag_is_down_only_with_the_queue_empty() {
        const THREADS: usize = 4;
        const EACH: usize = 4_000;
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let _feed = TestFeed::with_a_heap(&device);
        let title = vec![5u8; THREADS * EACH * 2];
        let start = title.as_ptr() as usize;
        // An arena for the feed, with room for every piece: no thread has upload memory made.
        let mut made = Some(crate::staging::tests::warp_arena(&device).0);
        assert!(feed().queue(start, start, start + 1, &mut made).is_ok(), "cut from the arena made");
        assert!(take_for_send(0).is_some(), "its first piece taken");
        let done = AtomicBool::new(false);
        let taken = std::thread::scope(|s| {
            let taker = s.spawn(|| {
                let (mut pieces, mut number) = (0usize, 1u64);
                loop {
                    let finished = done.load(Ordering::Acquire);
                    if queued() {
                        if let Some((copies, _)) = take_for_send(number) {
                            pieces += copies.iter().map(|q| q.pieces as usize).sum::<usize>();
                            number += 1;
                        }
                    } else if finished {
                        return pieces;
                    } else {
                        std::thread::yield_now();
                    }
                }
            });
            let queuers: Vec<_> = (0..THREADS)
                .map(|t| {
                    s.spawn(move || {
                        for i in 0..EACH {
                            let at = start + t * 2 * EACH + 3 * (i / 2) + i % 2;
                            assert!(feed().queue(start, at, at + 1, &mut None).is_ok(), "cut from the feed's arena");
                        }
                    })
                })
                .collect();
            for q in queuers {
                q.join().expect("a thread that queues");
            }
            done.store(true, Ordering::Release);
            taker.join().expect("the thread that takes")
        });
        let left = feed().queued.len();
        assert_eq!((taken, left), (THREADS * EACH, 0), "pieces taken, copies left with the flag down");
    }

    /// A submission's take of the feed's copies ([`take_for_send`]) answers them with the card buffer: two copies of four
    /// announced ranges here, three of them joined; an empty queue is taken as nothing. In diagnostics builds the take
    /// is counted, with the pieces the copies hold, for the copy queue's frame line (`taken_since`), and an empty one is
    /// not.
    #[test]
    fn a_take_answers_the_copies_and_counts_them_with_the_pieces_they_hold() {
        let _turn = crate::indirect::tests::warp_turn();
        let Some(device) = crate::inplace::tests::warp() else { return };
        let title = [9u8; 256];
        let start = title.as_ptr() as usize;
        let _feed = TestFeed::with_a_heap(&device);
        let card = {
            let mut feed = feed();
            let mut made = Some(crate::staging::tests::warp_arena(&device).0);
            for (from, to) in [(0, 10), (10, 30), (30, 31), (40, 50)] {
                assert!(feed.queue(start, start + from, start + to, &mut made).is_ok(), "cut from the arena made");
            }
            feed.heap.as_ref().expect("the feed's heap").card.buffer.clone()
        };
        #[cfg(feature = "diagnostics")]
        let counts = || TAKEN.each_ref().map(|c| c.load(Ordering::Relaxed));
        #[cfg(feature = "diagnostics")]
        let before = counts();
        let Some((queued, buffer)) = take_for_send(1) else { panic!("the copies queued are taken") };
        assert!(buffer == card, "with the card buffer");
        assert_eq!(queued.iter().map(|q| (q.at, q.len, q.pieces)).collect::<Vec<_>>(), [(0, 31, 3), (40, 10, 1)]);
        #[cfg(feature = "diagnostics")]
        let counted = counts();
        #[cfg(feature = "diagnostics")]
        assert_eq!([counted[0] - before[0], counted[1] - before[1]], [2, 4], "copies, pieces");
        assert!(take_for_send(2).is_none(), "nothing queued since");
        #[cfg(feature = "diagnostics")]
        assert_eq!(counts(), counted, "an empty take counts nothing");
    }

    /// With `LEONIDA_EVENT_MEMORY` off, the hooks in, announcements of the heap do not reach the feed (nothing is
    /// queued or cut, not even counted as dropped before the card buffer is made).
    #[test]
    fn with_the_switch_off_announcements_do_not_reach_the_feed() {
        const NAME: &str = "heapfeed::staging_tests::with_the_switch_off_announcements_do_not_reach_the_feed";
        if !crate::shadow::alone::is_child(NAME) {
            return crate::shadow::alone::run(NAME, &[("LEONIDA_EVENT_MEMORY", "0")]);
        }
        hooked();
        assert!(!on(), "the switch is off");
        let title = [7u8; 64];
        let start = title.as_ptr() as usize;
        written(start, 20, Event::Material);
        written(start + 20, 12, Event::Material);
        assert_eq!((COUNTS[DROPPED].load(Ordering::Relaxed), queued()), (0, false));
    }
}

/// The model's tests of the feed's queue (its `tests` module; ours has one of that name for diagnostics builds only).
/// The cuts they simulate are rounded up to 16 as the model's staging rounds them; the fed heap's here are cut
/// exactly (`Staging::exact`), which `staging_tests` covers on a feed of its own.
#[cfg(test)]
mod queue_tests {
    use super::*;
    use std::sync::Arc;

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
        // (Ours has no `heapfeed::send`, the model's path without its copy batching: `take_for_send` alone.)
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
}

#[cfg(all(test, feature = "diagnostics"))]
mod tests {
    use super::*;

    #[test]
    fn runs_join_bytes_less_than_a_gap_apart_and_keep_the_first_ones() {
        let went = vec![0u8; 400];
        let mut now = went.clone();
        for i in [3, 5, 100, 101 + RUN_GAP, 300] {
            now[i] = 1;
        }
        let (differing, runs) = runs_of(&now, &went);
        assert_eq!(differing, 5);
        // 3 and 5 are one run; 100 and 101 + RUN_GAP have RUN_GAP bytes between them, which is not under the gap; 300 is alone.
        assert_eq!(runs, vec![(3, 6), (100, 101), (101 + RUN_GAP, 102 + RUN_GAP), (300, 301)]);
        // More runs than are kept: the first ones are, the differing bytes are all counted.
        let went = vec![0u8; 1024];
        let mut many = went.clone();
        for run in 0..RUNS + 3 {
            many[run * 3 * RUN_GAP] = 1;
        }
        let (differing, runs) = runs_of(&many, &went);
        assert_eq!(differing, (RUNS + 3) as u64);
        assert_eq!(runs.len(), RUNS);
        assert_eq!(runs[0], (0, 1));
        assert_eq!(runs_of(&went, &went), (0, Vec::new()));
    }

    #[test]
    fn ranges_read_are_merged_where_they_touch() {
        let mut v = vec![(40, 50), (0, 10), (10, 20), (45, 60), (70, 80)];
        merge(&mut v);
        assert_eq!(v, vec![(0, 20), (40, 60), (70, 80)]);
    }

    #[test]
    fn outcomes_are_told_by_when_and_with_what_bytes_the_first_run_was_stated() {
        let stated = |landed, flips, same| Some(Stated { landed, flips, same });
        assert_eq!(outcome(stated(false, 0, true)), 0);
        assert_eq!(outcome(stated(false, 0, false)), 1);
        assert_eq!(outcome(stated(true, 0, true)), 2);
        assert_eq!(outcome(stated(true, 0, false)), 3);
        assert_eq!(outcome(stated(true, 2, true)), 4);
        assert_eq!(outcome(stated(true, 2, false)), 5);
        assert_eq!(outcome(None), 6);
    }

    #[test]
    fn a_differing_range_is_followed_to_the_announcement_that_covers_its_run_and_settled() {
        let start = 1000;
        let mut follow = Follow::new();
        // A submission that no test of the host finishes: the flight has not landed.
        let sent = Sent { number: u64::MAX, recorded: 0, queue: usize::MAX, held: false };
        let now = [1u8; 64];
        assert!(follow.add(start + 10, &now, "a test part", sent, &[(0, 4), (40, 41)]));
        // An announcement that covers the first run's first byte only: stated with bytes other than the list's.
        let model = [2u8; 128];
        follow.stated(start + 8, start + 20, &model, start);
        assert!(follow.ranges[0].runs[0].stated.is_some_and(|s| !s.same && s.flips == 0));
        assert!(follow.ranges[0].runs[1].stated.is_none());
        // The second run is not stated: the range is followed on until the flips are over.
        follow.flipped(1);
        assert_eq!(follow.ranges.len(), 1);
        follow.flipped(FOLLOW_FLIPS);
        assert!(follow.ranges.is_empty());
        let settled = SETTLED.lock().unwrap_or_else(|e| e.into_inner());
        let (_, n) = settled.iter().find(|(k, _)| *k == ("a test part", false)).unwrap();
        // Its first run was stated, the flight had not landed: before it landed, other bytes.
        assert_eq!(*n, [0, 1, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_range_asked_for_is_the_first_askers_and_names_the_program_whose_stage_binds() {
        let range = RangeForTest::new(0x1000, 0x9000);
        let mut reads = Reads::default();
        let ask = |who| crate::askwhy::Ask::sized(who, 64);
        {
            let _binding = Binding::stage("compute", "00112233445566778899");
            // (Binding only takes hold with the check on; the program is told only then.)
            reads.note(0x2000, 64, ask(crate::askwhy::Who::RootCbv));
            reads.note(0x2000, 64, ask(crate::askwhy::Who::Vertex));
        }
        reads.note(0x3000, 64, ask(crate::askwhy::Who::Index));
        // Outside the heap: not noted.
        reads.note(0x20000, 64, ask(crate::askwhy::Who::Index));
        assert_eq!(reads.ranges.len(), 2);
        assert_eq!(reads.ranges[0].2.0, "root CBV");
        assert_eq!(reads.ranges[1].2.0, "index buffer");
        assert!(reads.ranges[1].2.1.is_none());
        drop(range);
    }
}
