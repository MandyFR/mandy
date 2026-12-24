//! At a change of the render size, the surfaces of the size before leave the
//! card before those of the next are made (`LEONIDA_RESIZE_ROOM_FIRST`, on by
//! default).
//!
//! **What went wrong.** The title's frame reset releases its render targets
//! and its alias pool and makes them again. The host copies of the released
//! ones live on for some frames, in descriptor slots and staged views, beside
//! the new ones: 1.9 GB twice, on a card whose budget has 0.7 GB free. What is
//! made past the budget is put in the PC's memory by Windows, and **stays
//! there for as long as it lives**, however much room there is later. Measured
//! on an RTX 4070 Laptop 8 GB (Windows 11 26300) with a small program of ours
//! that makes the same heaps: 840 to 1492 MB of the new surfaces were read over
//! the bus for good, whether the old ones had gone or not. `Evict` and
//! `MakeResident` on them, one by one or together with everything else, with
//! the card emptied to 17 MB in between, changed nothing; nor did a change of
//! priority, a reservation, heaps of 64 MB in place of large ones (all of it past
//! the budget; with room, they are what finds it, `crate::poolheap`, "The heap in
//! pieces"), or room made and filled again. Only surfaces *made* while there is room are on the card:
//! with the old ones evicted before the new ones were made, 0 to 120 MB were
//! over the bus after each of four changes in a row.
//!
//! **The title's own order.** Its frame reset first ends the alias pool (every
//! object of it released, its addresses given back), then goes through its
//! owners of other targets, each letting go of its own and making them again
//! (the second of them sets the sizes, which is where the layer takes up a new
//! mode), and last reserves the next pool and makes everything in it, views and
//! all. Only then does its render thread begin a frame. So the next pool is on
//! the card before that frame, and a first try, which took the past surfaces
//! off the card as the frame began, came too late for it.
//!
//! **What is done.** The title releases an object, and its host copy is noted,
//! with the depth twins of it ([`released`]). As the sizes are set
//! ([`reset_begins`]) the past pool has no object left: its heaps go there if the
//! next size is larger, which is room for every target made after; else the next
//! pool takes them over ([`past_heap`]). The released targets go when they come to
//! some hundred MB, before the title makes another, and all of them before its
//! next pool ([`making`]). What still shows them, view slots and staged views, is
//! let go of first ([`let_go`]), so that they are destroyed there and then: their
//! memory is free, and Windows' commit with it, on a card of any size. (On an RTX
//! 5080 16 GB in 4K the two sizes together took the card from 13 GB to 20 and the
//! commit to its end.) What something else holds is evicted where the card has no
//! room for both sizes ([`take_off`]).
//!
//! **No room.** A change whose surfaces would not fit even so first asks the
//! streamed textures for the room ([`ask`]), and waits for the next start where that
//! is not enough either (`crate::dlss`, [`room`]).
//!
//! **Why nothing reads what goes.** Only what the title released is
//! touched: by its own rule no list of its own that has not finished names it,
//! and the memory it had there is no longer its. Before the first step of its
//! reset it waits for every frame it has sent. The card is idle at that
//! moment, by the same gate under which the layer destroys such an object at
//! once ([`crate::host::sendprep::idle`]): every submission has landed, every
//! queue has come to its end and none can be sent meanwhile. The slots and
//! staged views that still show such a texture keep it alive, not in use: they
//! go as before, a few frames later. A texture with an upload of the layer's
//! still to come is left alone, and the past pool's heap is where the title kept
//! an object of it ([`Gone::keep_pool`]).
//!
//! **No deadlock.** No lock is waited for with another held but this module's
//! own, taken last but for the alias pool's: the gate is tried, not waited for,
//! and every wait has an end ([`IDLE`]), after which the surfaces are made as
//! they were before this. The one wait with the alias pool's lock held is made
//! ahead without it ([`past_waits`]), and looked at again there for [`SOON`].
//!
//! **If some stay in the PC's memory all the same** (the new size is larger, a
//! streamed texture was quicker), making them again is the only cure, and the
//! title's frame reset is what makes them again: it is asked for once more
//! ([`verdict`]; `LEONIDA_RESIZE_AGAIN`, on by default), only while frames are
//! slow, only with room for all of it, and once.

mod zeros;

use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{D3D12_HEAP_DESC, ID3D12Heap, ID3D12Pageable, ID3D12Resource};
use windows::core::Interface;

use crate::demoted::Group;

pub(crate) mod ask;

/// The least bytes of a released texture worth evicting by name.
const LEAST: u64 = 1 << 20;

/// What the title released since the last frame began or the last eviction: its
/// host copies' own memory, with its bytes, and the past pool's heaps.
#[derive(Default)]
struct Gone {
    textures: Vec<(ID3D12Resource, u64)>,
    texture_bytes: u64,
    heaps: Vec<ID3D12Heap>,
    heap_bytes: u64,
    /// The numbers of the past pool's layouts (`crate::poolheap`).
    layouts: Vec<u64>,
    /// When the first and the last texture were released.
    when: Option<(Instant, Instant)>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Gone {}

impl Gone {
    const fn new() -> Self {
        Gone { textures: Vec::new(), texture_bytes: 0, heaps: Vec::new(), heap_bytes: 0, layouts: Vec::new(), when: None }
    }

    /// The past pool's part, and the rest.
    fn split(mut self) -> (Gone, Gone) {
        (self.keep_pool(), self)
    }

    /// Takes the past pool's part out of it, while the title holds an object of
    /// that pool: its memory there is no longer the title's, but that no list
    /// names the object is then not said by its release.
    fn keep_pool(&mut self) -> Gone {
        Gone {
            heaps: std::mem::take(&mut self.heaps),
            heap_bytes: std::mem::take(&mut self.heap_bytes),
            layouts: std::mem::take(&mut self.layouts),
            ..Gone::new()
        }
    }

    fn put_back(&mut self, g: Gone) {
        self.textures.extend(g.textures);
        self.texture_bytes += g.texture_bytes;
        self.heaps.extend(g.heaps);
        self.heap_bytes += g.heap_bytes;
        self.layouts.extend(g.layouts);
        self.when = match (self.when, g.when) {
            (Some((a, b)), Some((c, d))) => Some((a.min(c), b.max(d))),
            (a, b) => a.or(b),
        };
    }
}

static GONE: Mutex<Gone> = Mutex::new(Gone::new());
/// Whether [`GONE`] holds anything, for a frame's begin that has nothing to do.
static ANY: AtomicBool = AtomicBool::new(false);
/// Bytes released and not noted since the last frame began, by why ([`Left`]).
static LEFT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn gone() -> std::sync::MutexGuard<'static, Gone> {
    GONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why a texture the title released, with memory of its own, is not noted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    /// Under [`LEAST`].
    Small = 0,
    /// Neither a target, a depth buffer nor a texture shaders write: the
    /// title's streaming, which is not a frame reset's.
    ReadOnly = 1,
    /// The title fills or wrote it by a lock: an upload of the layer's may name
    /// it still.
    Written = 2,
}

/// Whether a texture the title released is noted; one of the alias pool's
/// (`pooled`) goes with its heap.
fn noted(pooled: bool, written: bool, bytes: u64, flags: u32) -> Result<(), Option<Left>> {
    match () {
        () if pooled => Err(None),
        () if flags & 7 == 0 => Err(Some(Left::ReadOnly)),
        () if written => Err(Some(Left::Written)),
        () if bytes < LEAST => Err(Some(Left::Small)),
        () => Ok(()),
    }
}

/// The title released a texture whose host copy, or a depth twin of it, is
/// `texture`.
pub(crate) fn released(texture: &ID3D12Resource, pooled: bool, written: bool, bytes: u64, flags: u32) {
    if !crate::perf_flags::resize_room_first() {
        return;
    }
    match noted(pooled, written, bytes, flags) {
        Ok(()) => {
            let now = Instant::now();
            let mut g = gone();
            g.textures.push((texture.clone(), bytes));
            g.texture_bytes += bytes;
            g.when = Some((g.when.map_or(now, |(first, _)| first), now));
            ANY.store(true, Release);
        }
        Err(Some(why)) => _ = LEFT[why as usize].fetch_add(bytes, Relaxed),
        Err(None) => {}
    }
}

/// A placement of the alias pool is over: its layout `id`, of `heaps`, of `bytes`.
pub(crate) fn pool_over(id: u64, heaps: &[ID3D12Heap], bytes: u64) {
    if heaps.is_empty() || !crate::perf_flags::resize_room_first() {
        return;
    }
    let mut g = gone();
    g.heaps.extend_from_slice(heaps);
    g.heap_bytes += bytes;
    g.layouts.push(id);
    ANY.store(true, Release);
}

/// Whether there is no room for the surfaces of both sizes: `to_come` bytes are
/// still to be made beside the `used`. By the room left, whatever the card's size.
fn short(used: u64, to_come: u64, budget: u64) -> bool {
    #[cfg(test)]
    if SHORT_OF_ROOM.load(Relaxed) {
        return true;
    }
    used.saturating_add(to_come) > budget
}

/// For a card test of its own process: as if the card were full.
#[cfg(test)]
static SHORT_OF_ROOM: AtomicBool = AtomicBool::new(false);

/// The pool's placements as of the last frame begun ([`frame_begins`]).
static PLACED: AtomicU64 = AtomicU64::new(0);

/// Whether the title placed its pool anew since the last look; the first
/// placement seen is the start's.
fn placed_anew(placements: u64) -> bool {
    let before = PLACED.swap(placements, Relaxed);
    before != 0 && before != placements
}

/// A frame reset of the title's, from its first step to the next frame's begin.
struct Reset {
    began: Instant,
    /// The pool's placements when its past heaps were last looked for.
    placed: u64,
    /// The submissions started, as last looked at, and when it began.
    sent: u64,
    sent_first: u64,
    /// The host copies made when it began.
    copies: u64,
    /// Memory of the targets' and the pool's priority in the PC's memory then.
    out_before: u64,
    /// When the first new surface was asked for.
    first_new: Option<Duration>,
    /// When the first and the last texture noted were released, before (less
    /// than nought) or after it began, in milliseconds.
    released: Option<(i64, i64)>,
    /// What was evicted, in words.
    steps: Vec<String>,
    /// Why some of it was not.
    not: Vec<String>,
    /// The next size is larger ([`reset_begins`]).
    grows: bool,
    /// Slots and staged views let go of here ([`let_go`]).
    shown: usize,
    /// The card was not idle at a new surface: tried again at the frame's begin
    /// only, no surface after it waits.
    late: bool,
}

impl Reset {
    fn new() -> Self {
        let sent = crate::host::submissions().0;
        Reset {
            began: Instant::now(),
            placed: PLACED.load(Relaxed),
            sent,
            sent_first: sent,
            copies: crate::resource::COPIES_MADE.load(Relaxed),
            out_before: crate::host::host_if_initialized()
                // SAFETY: a plain query of the live device.
                .and_then(|h| crate::demoted::now(unsafe { h.device.GetAdapterLuid() }))
                .map_or(0, |g| g.demoted[3] + g.demoted[4]),
            first_new: None,
            released: None,
            steps: Vec::new(),
            not: Vec::new(),
            grows: true,
            shown: 0,
            late: false,
        }
    }

    fn note_released(&mut self, when: Option<(Instant, Instant)>) {
        let Some((first, last)) = when else { return };
        let since = |at: Instant| match at.checked_duration_since(self.began) {
            Some(after) => after.as_millis() as i64,
            None => -(self.began.duration_since(at).as_millis() as i64),
        };
        let (first, last) = (since(first), since(last));
        self.released = Some(self.released.map_or((first, last), |(a, b)| (a.min(first), b.max(last))));
    }
}

static RESET: Mutex<Option<Reset>> = Mutex::new(None);
/// Whether [`RESET`] is there: what every making of a surface asks.
static OPEN: AtomicBool = AtomicBool::new(false);

fn reset() -> std::sync::MutexGuard<'static, Option<Reset>> {
    RESET.lock().unwrap_or_else(|e| e.into_inner())
}

/// Left free besides the next surfaces: what the driver, the upscaler's new
/// feature and the streaming take meanwhile.
const SPARE: u64 = 128 << 20;

/// How much the alias pool and the targets take at a render size, against
/// another, as a line in the share of the output's pixels rendered. Measured in
/// runs of the title at 1440p (pool and targets, MB): 802 + 454 at half the
/// sides, 843 + 502 at 0.58, 937 + 556 at two thirds, 1451 + about 850 at all.
fn weight(scale: f32) -> u64 {
    let share = f64::from(scale.clamp(0.1, 1.0)).powi(2);
    (880.0 + 1420.0 * share) as u64
}

/// What the card has to take in at a change from surfaces of `now` bytes: what
/// the next size is larger by where those before go first (`in_place`), else all
/// of it beside them; and `besides`.
fn needs(now: u64, from: f32, to: f32, besides: u64, in_place: bool) -> u64 {
    let next = now / weight(from) * weight(to);
    besides + if in_place { next.saturating_sub(now) } else { next }
}

/// Whether `more` bytes find room beside the `used` of `budget`, and in the
/// commit left. A change that needs nothing more always does.
#[cfg(test)]
fn has_room(more: u64, used: u64, budget: u64, commit: Option<u64>) -> bool {
    short_of(more, used, budget, commit) == Some(0)
}

/// What is missing on the card for `more` bytes beside the `used` of `budget`; 0 too
/// for a change that needs nothing more. `None`: it is the commit left that is short,
/// which nothing on the card gives.
fn short_of(more: u64, used: u64, budget: u64, commit: Option<u64>) -> Option<u64> {
    if more == 0 {
        return Some(0);
    }
    commit.is_none_or(|left| more + SPARE <= left).then(|| (used + more + SPARE).saturating_sub(budget))
}

/// The choice of render size a room is for: the number `crate::dlss` knows it by,
/// the scale before it and its own, and what it takes `besides` its surfaces.
#[derive(Clone, Copy)]
pub(crate) struct Choice {
    pub(crate) id: u64,
    pub(crate) from: f32,
    pub(crate) to: f32,
    pub(crate) besides: u64,
}

/// Whether the card has room for the surfaces of the choice `c` in place of those
/// before, by the system's figures, and Windows' commit too, which what is made on
/// the card counts in. By what is left, on a card of any size: an RTX 5080 16 GB in
/// 4K went from 13 GB to 20 for a budget of 14.6 at a change, and allocations failed.
/// There is where nothing is known. With `asks`, the room that is short is asked for
/// ([`ask`]), and this is called again until it answers.
pub(crate) fn room(c: Choice, asks: bool) -> ask::Room {
    if asks && ask::looked_just_now(c.id, Instant::now()) {
        return ask::Room::Coming;
    }
    let Some(f) = crate::cardmem::figures() else { return ask::Room::There };
    let (from, to) = (c.from, c.to);
    let now = crate::poolheap::held_now() + crate::resource::own_targets();
    let more = needs(now, from, to, c.besides, crate::perf_flags::resize_room_first());
    let commit = crate::ram::commit_free();
    let card = || {
        let [heaps, taken] = crate::texheap::bytes().unwrap_or_default();
        let [budget, shown] = crate::pager::textures();
        short_of(more, f.used, f.unplanned, commit).map(|short| ask::Card {
            short,
            aim: f.unplanned.saturating_sub(more + SPARE),
            heaps,
            taken,
            kept: crate::mips::kept_bytes(),
            budget,
            shown,
        })
    };
    if asks {
        // (Where the commit is short, nothing on the card would help.)
        let none = || ask::Card { short: u64::MAX, ..ask::Card::default() };
        return ask::asked(c.id, from, card().unwrap_or_else(none), Instant::now());
    }
    let found = card().map_or(ask::Room::No, ask::judged);
    let mb = |b: u64| b >> 20;
    tracing::info!(
        from,
        to,
        surfaces_mb = mb(now),
        more_mb = mb(more),
        used_mb = mb(f.used),
        budget_mb = mb(f.unplanned),
        commit_free_mb = commit.map(mb),
        "render size: {}",
        match found {
            ask::Room::There => "the card has room for the next one's surfaces",
            ask::Room::Coming => "no room on the card for the next one's surfaces: it is asked of the streamed textures (LEONIDA_RESIZE_ASK_ROOM)",
            ask::Room::No => "no room on the card for the next one's surfaces: the change waits for the next start",
        }
    );
    found
}

/// The title's frame reset sets its sizes, the first thing it makes again
/// (`crate::dlss::resetting`). The start's, before a frame, is none.
///
/// The title has released the past pool by now, all of it
/// ([`crate::poolheap::reset_begins`]). Where the next size `grows` and the pool
/// is one heap, it leaves the card here, which is room for all the targets made
/// before the next pool; else its heaps are kept for that pool ([`past_heap`]).
pub(crate) fn reset_begins(grows: bool) {
    if PLACED.load(Relaxed) == 0 || !crate::perf_flags::resize_room_first() {
        return;
    }
    let mut r = Reset::new();
    r.grows = grows;
    SLACK.store(0, Relaxed);
    POOL_BEGUN.store(false, Relaxed);
    // (About as much is to be made as there was.)
    let both = crate::poolheap::held_now() + crate::resource::own_targets();
    let short = crate::cardmem::figures().is_some_and(|f| short(f.used, both, f.system));
    let was = std::mem::replace(&mut *past(), Past::new(r.sent, r.out_before >= PART, short));
    crate::poolheap::reset_begins();
    // (Set apart, for [`Past::goes_at_begin`].)
    let noted = std::mem::take(&mut *gone()).split();
    past().pool.put_back(noted.0);
    back(noted.1);
    if past().goes_at_begin(grows) {
        r.shown += let_go();
    }
    make_room(&mut r, At::Begin);
    *reset() = Some(r);
    OPEN.store(true, Release);
    drop(was);
}

/// Where in a frame reset room is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    /// Its first step.
    Begin,
    /// Before a target.
    Target,
    /// Before a copy in the alias pool.
    Pool,
    /// After it: the next frame's begin.
    Frame,
}

/// The bytes that left the card at the reset's begin, for the targets made after.
static SLACK: AtomicU64 = AtomicU64::new(0);
/// The title began to make its next pool.
static POOL_BEGUN: AtomicBool = AtomicBool::new(false);

/// Whether `bytes` of released targets leave the card there, `slack` having left
/// at the begin. Before a target only once they are worth it: each time waits for
/// the card, there are more than a hundred of them, and what is made meanwhile
/// has the slack. The pool is made last, and in one go.
fn enough(at: At, bytes: u64, slack: u64) -> bool {
    bytes >= if matches!(at, At::Begin | At::Target) { WORTH.max(slack / 2) } else { 1 }
}

/// Lets go of all that still shows what the title released, with the card idle:
/// the slots of its views and the staged views, which else go a few frames later.
/// The title waited for its last frame before the reset, so none of its lists is
/// still to come. How many. No lock of the layer's is held.
fn let_go() -> usize {
    let mut sent = crate::host::submissions().0;
    idle(&mut sent, IDLE, |_| {
        let keys = crate::poolheap::views_now();
        let slots = if keys.is_empty() { 0 } else { crate::descriptor::unmake_reset_views(&keys) };
        slots as usize + crate::descriptor::stage::sweep_now()
    })
    .unwrap_or(0)
}

/// The title makes an object: a target, or something in its alias pool
/// (`pools`). What it released before goes first. No lock of the layer's is held.
#[inline]
pub(crate) fn making(pools: bool) {
    if !OPEN.load(Acquire) {
        return;
    }
    let bytes = gone().texture_bytes;
    let begins = pools && !POOL_BEGUN.swap(true, Relaxed);
    if begins || (bytes > 0 && enough(if pools { At::Pool } else { At::Target }, bytes, SLACK.load(Relaxed))) {
        let shown = let_go();
        if let Some(r) = reset().as_mut() {
            r.shown += shown;
        }
        before_new(pools);
    }
}

thread_local! {
    /// This thread makes no room ([`apart`]).
    static APART: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f`, in which this thread makes textures but no room for them: making room
/// waits for all that was submitted, and the thread that submits would wait for
/// itself until the wait ends ([`IDLE`]), with no more room made in that reset.
pub(crate) fn apart<R>(f: impl FnOnce() -> R) -> R {
    let was = APART.replace(true);
    let made = f();
    APART.set(was);
    made
}

/// Whether a frame reset of the title's is under way.
pub(crate) fn under_way() -> bool {
    OPEN.load(Acquire)
}

/// A host copy is about to be made: a target's, or one in the alias pool
/// (`pools`). Under that texture's own lock at most. (Where another thread is at
/// it, this one goes on.)
#[inline]
pub(crate) fn before_new(pools: bool) {
    if OPEN.load(Acquire) && !APART.get() {
        let mut guard = match RESET.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        if let Some(r) = guard.as_mut() {
            let since = r.began.elapsed();
            r.first_new.get_or_insert(since);
            if !r.late {
                make_room(r, if pools { At::Pool } else { At::Target });
            }
            r.late = r.late || (pools && !past_waits());
        }
    }
}

/// The title's render thread begins a frame: after its frame reset, before a
/// list of the frame is recorded. No lock of the layer's is held.
pub(crate) fn frame_begins() {
    let anew = placed_anew(crate::regions::pool_placements());
    if (anew || OPEN.load(Acquire)) && crate::perf_flags::resize_room_first() {
        let mut r = reset().take().unwrap_or_else(|| Reset {
            // (A placement with no first step seen: its past heaps are still to
            // be looked for.)
            placed: 0,
            ..Reset::new()
        });
        OPEN.store(false, Release);
        r.shown += let_go();
        make_room(&mut r, At::Frame);
        say(&r);
        watch(Instant::now());
    }
    if ANY.swap(false, AcqRel) {
        // No frame reset, or an object of the past pool the title kept: they go
        // as they always did.
        drop(std::mem::take(&mut *gone()));
    }
    for left in &LEFT {
        if left.load(Relaxed) != 0 {
            left.store(0, Relaxed);
        }
    }
    look_after();
}

/// The longest wait for the card to be idle, and for the memory to be free.
const IDLE: Duration = Duration::from_millis(300);
/// The same with the alias pool's lock held ([`past_heap`]), after the wait made
/// without it ([`past_waits`]): long enough to see that the card is idle still.
const SOON: Duration = Duration::from_millis(30);
const FREED: Duration = Duration::from_millis(120);
/// Memory beside the card that a heap of the pool may be part of.
const PART: u64 = 32 << 20;
/// Memory worth waiting for the card, and for it to be free.
const WORTH: u64 = 128 << 20;

/// Takes the textures noted off the card ([`enough`], [`take_off`]), and sets the
/// past pool's heaps apart for the next layout ([`PAST`]). Those heaps go here at
/// the begin of a reset to a larger size, or with some of the memory beside the
/// card already, and at the frame's begin, no layout having asked for them.
fn make_room(r: &mut Reset, at: At) {
    let placements = crate::regions::pool_placements();
    if r.placed != placements {
        r.placed = placements;
        // (Its layouts over are noted: [`pool_over`].)
        crate::poolheap::trim_layouts();
    }
    if ANY.swap(false, AcqRel) {
        let mut g = std::mem::take(&mut *gone());
        r.note_released(g.when);
        if !g.layouts.is_empty() {
            past().pool.put_back(g.keep_pool());
        }
        if g.texture_bytes > 0 && !enough(at, g.texture_bytes, SLACK.load(Relaxed)) {
            back(g);
        } else if g.texture_bytes > 0 {
            match take_off(g, &mut r.sent, IDLE) {
                Ok(taken) => {
                    let when = match at {
                        At::Begin => "at its begin",
                        At::Target | At::Pool => "before a new surface",
                        At::Frame => "at the frame's begin",
                    };
                    r.steps.push(taken.step(r.began, when));
                }
                Err((Some(g), _)) if at != At::Frame => {
                    r.late = at != At::Begin;
                    back(g);
                }
                Err((_, why)) => r.not.push(why),
            }
        }
    }
    // Whether the title has released all of the past pool by now. (Asked with
    // [`PAST`] let go of: under it no other lock is taken.)
    let layouts = past().pool.layouts.clone();
    let kept = if layouts.is_empty() { 0 } else { crate::poolheap::unreleased(&layouts) };
    let goes = {
        let mut past = past();
        past.kept = kept;
        at == At::Frame || (at == At::Begin && past.goes_at_begin(r.grows))
    };
    if goes {
        let pool = std::mem::take(&mut past().pool);
        if pool.heap_bytes > 0 {
            if kept > 0 && !pool_whatever() {
                r.not.push(format!("the past pool, {} MB: the title kept {kept} of its objects", pool.heap_bytes >> 20));
                if at == At::Begin {
                    past().pool = pool;
                }
            } else {
                let when = if at == At::Begin { "at its begin" } else { "at the frame's begin, no layout having asked for it" };
                match take_off(pool, &mut r.sent, IDLE) {
                    Ok(taken) => {
                        if at == At::Begin {
                            SLACK.store(taken.destroyed + taken.evicted, Relaxed);
                        }
                        r.steps.push(taken.step(r.began, when));
                    }
                    // (The next pool's making tries again.)
                    Err((Some(pool), _)) if at == At::Begin => past().pool = pool,
                    Err((_, why)) => r.not.push(why),
                }
            }
        }
    }
}

/// Noted again, for the next try.
fn back(g: Gone) {
    gone().put_back(g);
    ANY.store(true, Release);
}

/// What was taken off the card at once, for the line on the reset.
struct Taken {
    began: Instant,
    pool: u64,
    textures: usize,
    texture_bytes: u64,
    /// Bytes nothing else held, destroyed; bytes evicted; bytes something still
    /// shows, left where they are as the card has room for both sizes.
    destroyed: u64,
    evicted: u64,
    left: u64,
    /// Until the card was found idle and the calls had returned, and until the
    /// memory was free by the kernel's count.
    took: Duration,
    freed: Duration,
}

impl Taken {
    fn step(&self, reset: Instant, when: &str) -> String {
        let pool = if self.pool > 0 { format!("the past pool's {} MB", self.pool >> 20) } else { String::new() };
        let textures = if self.textures > 0 { format!("{} textures of {} MB", self.textures, self.texture_bytes >> 20) } else { String::new() };
        format!(
            "at {} ms, {when}: {pool}{textures}, {} MB destroyed, {} evicted, {} left (in {} ms, free after {} ms)",
            self.began.saturating_duration_since(reset).as_millis(),
            self.destroyed >> 20,
            self.evicted >> 20,
            self.left >> 20,
            self.took.as_millis(),
            self.freed.as_millis()
        )
    }
}

const LATE: &str = "the card was not idle in time";

/// Takes `g` off the card once it is idle. What nothing else holds is destroyed,
/// its memory and its share of Windows' commit free at once; what something still
/// shows is evicted where the card has no room for both sizes, and goes later. On
/// a card of any size. `Err`: why not, and `g` again where the card was not idle.
/// Takes no lock of the layer's that is held for long, and waits no longer than
/// `longest` ([`IDLE`]) and [`FREED`].
fn take_off(g: Gone, sent: &mut u64, longest: Duration) -> Result<Taken, (Option<Gone>, String)> {
    let bytes = g.texture_bytes + g.heap_bytes;
    // (About as much as goes is still to be made, and what went at the begin.)
    let to_come = bytes + SLACK.load(Relaxed);
    let short = crate::cardmem::figures().is_some_and(|f| short(f.used, to_come, f.system));
    let began = Instant::now();
    let mut taken = Taken {
        began,
        pool: g.heap_bytes,
        textures: g.textures.len(),
        texture_bytes: g.texture_bytes,
        destroyed: 0,
        evicted: 0,
        left: 0,
        took: Duration::ZERO,
        freed: Duration::ZERO,
    };
    let mut waits = Some(g);
    let done = idle(sent, longest, |device| {
        let (destroyed, held) = destroy(waits.take().unwrap_or_default());
        let of_held = held.iter().map(|h| h.1).sum::<u64>();
        taken.destroyed = destroyed;
        if !short || held.is_empty() {
            taken.left = of_held;
            return Ok(());
        }
        taken.evicted = of_held;
        let objects: Vec<Option<ID3D12Pageable>> = held.into_iter().map(|h| Some(h.0)).collect();
        // SAFETY: live objects of this device, which nothing on a queue names:
        // every queue is at its end and nothing is sent meanwhile.
        unsafe { device.Evict(&objects) }
    });
    taken.took = began.elapsed();
    match done {
        Some(Ok(())) => {
            if short && bytes >= WORTH && let Some(host) = crate::host::host_if_initialized() {
                // SAFETY: a plain query of the live device.
                let adapter = unsafe { host.device.GetAdapterLuid() };
                settled(|| crate::demoted::now(adapter), FREED);
            }
            taken.freed = began.elapsed().saturating_sub(taken.took);
            Ok(taken)
        }
        Some(Err(e)) => Err((None, format!("{} MB: refused by the host: {e}", bytes >> 20))),
        None => Err((waits, LATE.to_owned())),
    }
}

/// Destroys what of `g` nothing else holds: its bytes, and the rest, each once.
/// The heaps in their order: each holds the next (`crate::poolheap`).
fn destroy(g: Gone) -> (u64, Vec<(ID3D12Pageable, u64)>) {
    let mut seen = std::collections::HashSet::new();
    let mut destroyed = 0;
    let mut held = Vec::new();
    let heaps = g.heaps.into_iter().filter_map(|h| Some((h.cast::<ID3D12Pageable>().ok()?, crate::poolheap::heap_size(&h))));
    let textures = g.textures.into_iter().filter_map(|(t, bytes)| Some((t.cast::<ID3D12Pageable>().ok()?, bytes)));
    let mut objects: Vec<(ID3D12Pageable, u64)> = heaps.chain(textures).collect();
    objects.retain(|(object, _)| seen.insert(object.as_raw() as usize));
    for (object, bytes) in objects {
        if crate::host::references(&object) == 1 {
            destroyed += bytes;
            drop(object);
        } else {
            held.push((object, bytes));
        }
    }
    (destroyed, held)
}

/// The past pool's heaps while the reset runs, until the next layout is made.
/// Its lock is taken last: the alias pool's own is held when the next layout
/// asks ([`past_heap`], [`past_too_small`]).
struct Past {
    pool: Gone,
    /// Its objects the title had not released when last asked.
    kept: usize,
    /// The submissions started, as last looked at.
    sent: u64,
    /// What was done, for the reset's line.
    steps: Vec<String>,
    /// Taken by the next layout: heaps, bytes.
    reused: [u64; 2],
    /// How long the zeros given to those took, in ms ([`took_over`]).
    zeroed_ms: Option<f64>,
    /// The card was found idle at `sent` submissions.
    idle: bool,
    /// Targets or the pool were in the PC's memory as the reset began: a heap
    /// taken over would stay there.
    out: bool,
    /// The card had no room for both sizes then.
    short: bool,
}

impl Past {
    const fn new(sent: u64, out: bool, short: bool) -> Self {
        Past { pool: Gone::new(), kept: 0, sent, steps: Vec::new(), reused: [0; 2], zeroed_ms: None, idle: false, out, short }
    }

    /// Whether the next layout may take one of its heaps.
    fn takes(&self) -> bool {
        self.kept == 0 && !self.out && crate::perf_flags::resize_keep_pool()
    }

    /// Whether its heaps go as the reset begins, not to be taken over. One heap
    /// serves no larger pool; pieces do, with others added: what is on the card
    /// stays, and the targets made meanwhile do not break up the room it had.
    fn goes_at_begin(&self, grows: bool) -> bool {
        !self.takes() || (grows && self.pool.heaps.len() < 2)
    }
}

static PAST: Mutex<Past> = Mutex::new(Past::new(0, false, false));

fn past() -> std::sync::MutexGuard<'static, Past> {
    PAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a past heap of `has` bytes serves a layout of `needs`: it holds it,
/// and a quarter more at most is left over. (A pool made at 0.67 of the output
/// serves every smaller size; one made at the output's own does not stay.)
fn serves(has: u64, needs: u64) -> bool {
    has >= needs && has - needs <= needs / 4
}

/// The next pool is about to be laid out: waits for the card for [`past_heap`],
/// which is asked with the alias pool's lock held. A submission that had begun
/// waited for that lock, and [`past_heap`] for that submission, until its time was
/// up and the past heap was given up for a new one. No lock but the reset's own is
/// held here. Nothing to do once the layout is made. `false`: the card was not idle
/// in time.
fn past_waits() -> bool {
    let mut sent = {
        let past = past();
        if past.pool.heaps.is_empty() || (past.idle && crate::host::submissions().0 == past.sent) {
            return true;
        }
        past.sent
    };
    let found = idle(&mut sent, IDLE, |_| ()).is_some();
    let mut past = past();
    (past.sent, past.idle) = (sent, found);
    found
}

/// A past heap of the pool for one of the layout being made in a frame reset,
/// which is to be as `desc` says: its memory is on the card and stays there,
/// where what is made anew has to find room among what is on its way out.
/// `None`: none serves, and those there are have left the card.
///
/// Its bytes are what the past layout left, until the layout has all its heaps
/// ([`took_over`]). The past members that slots still show lie there too: nothing
/// reads them (module comment).
pub(crate) fn past_heap(desc: &D3D12_HEAP_DESC) -> Option<ID3D12Heap> {
    if !OPEN.load(Acquire) {
        return None;
    }
    let mut guard = past();
    let past = &mut *guard;
    if past.pool.heaps.is_empty() || (past.kept > 0 && !pool_whatever()) {
        return None;
    }
    let found = past.pool.heaps.iter().position(|heap| {
        // SAFETY: a plain query of a live heap.
        let has = unsafe { heap.GetDesc() };
        serves(has.SizeInBytes, desc.SizeInBytes)
            && has.Flags == desc.Flags
            && has.Alignment % desc.Alignment.max(1) == 0
            && has.Properties.Type == desc.Properties.Type
    });
    if let Some(at) = found.filter(|_| past.takes() && zeros::can_be_given(desc.Flags)) {
        // (With the card idle, as for an eviction: nothing sent before reads it.)
        if !past.idle || crate::host::submissions().0 != past.sent {
            past.idle = idle(&mut past.sent, SOON, |_| ()).is_some();
        }
        if past.idle {
            let heap = past.pool.heaps.remove(at);
            crate::poolheap::unchain(&heap);
            let has = crate::poolheap::heap_size(&heap);
            past.reused = [past.reused[0] + 1, past.reused[1] + has];
            past.pool.heap_bytes = past.pool.heap_bytes.saturating_sub(has);
            return Some(heap);
        }
    }
    let rest = std::mem::take(&mut past.pool);
    let began = Instant::now();
    match take_off(rest, &mut past.sent, SOON) {
        Ok(taken) => past.steps.push(taken.step(began, "after that, before a new heap of the pool")),
        Err((_, why)) => past.steps.push(format!("the past pool NOT off the card: {why}")),
    }
    None
}

/// The next layout has its heaps, `taken` of them from [`past_heap`]: they are
/// given the zeros a new heap has ([`zeros`]), before anything is made in them.
pub(crate) fn took_over(taken: &[ID3D12Heap]) {
    let how = crate::perf_flags::zero_pool();
    if taken.is_empty() || how == crate::perf_flags::ZeroPool::Off {
        return;
    }
    match zeros::give(taken, how) {
        Ok(ms) => past().zeroed_ms = Some(ms),
        Err(why) => past().steps.push(format!("the pool's memory NOT given zeros: {why}")),
    }
}

/// Whether a layout of `bytes` is being made in a frame reset and no past heap
/// serves it whole: it is cut into pieces then (`crate::poolheap`, "The heap in
/// pieces"), and takes those of the past one one by one ([`past_heap`]). Not
/// where the card had room for both sizes: one heap there, as at the start. (On
/// one that had not, what the past surfaces gave back lies in many stretches.)
pub(crate) fn past_too_small(bytes: u64) -> bool {
    if !OPEN.load(Acquire) {
        return false;
    }
    let short = crate::cardmem::figures().is_some_and(|f| short(f.used, bytes, f.system));
    let past = past();
    (short || past.short) && !(past.takes() && past.pool.heaps.iter().any(|h| serves(crate::poolheap::heap_size(h), bytes)))
}

/// `LEONIDA_RESIZE_ROOM_FIRST=all`: the past pool leaves the card although the
/// title kept objects of it ([`Gone::keep_pool`]).
fn pool_whatever() -> bool {
    std::env::var("LEONIDA_RESIZE_ROOM_FIRST").is_ok_and(|v| v.trim().eq_ignore_ascii_case("all"))
}

/// Runs `work` with the card idle ([`crate::host::sendprep::idle`]) and the
/// title's submit thread out of lists of the frames before: nothing was sent
/// since the last look, or for [`QUIET`]. (The title waits for both itself before
/// it releases anything at a frame reset; this does not take its word for it.)
/// `None`: not within `longest`.
fn idle<T>(
    sent: &mut u64,
    longest: Duration,
    work: impl FnOnce(&windows::Win32::Graphics::Direct3D12::ID3D12Device) -> T,
) -> Option<T> {
    const QUIET: Duration = Duration::from_millis(20);
    let began = Instant::now();
    let mut work = Some(work);
    while began.elapsed() < longest {
        let now = crate::host::submissions().0;
        if now != *sent {
            *sent = now;
            std::thread::sleep(QUIET);
            continue;
        }
        let left = longest.saturating_sub(began.elapsed());
        match crate::host::sendprep::idle(left, now, |device| work.take().map(|work| work(device))) {
            Ok(done) => return done,
            Err(crate::host::sendprep::Busy::Late) => return None,
            Err(crate::host::sendprep::Busy::Moved) => {}
        }
    }
    None
}

/// The line on a reset.
fn say(r: &Reset) {
    let mb = |b: u64| b >> 20;
    let left = |why: Left| mb(LEFT[why as usize].load(Relaxed));
    let figures = crate::cardmem::figures();
    let budget_mb = figures.map_or(0, |f| mb(f.system));
    let (steps, reused, zeroed_ms) = {
        let mut past = past();
        (std::mem::take(&mut past.steps), std::mem::take(&mut past.reused), past.zeroed_ms.take())
    };
    let steps: Vec<&str> = r.steps.iter().chain(&steps).map(String::as_str).collect();
    let [out_mb, on_card_mb, asked_mb] = crate::host::host_if_initialized()
        // SAFETY: a plain query of the live device.
        .and_then(|h| crate::demoted::now(unsafe { h.device.GetAdapterLuid() }))
        .map_or([0; 3], |g| [mb(g.all()), mb(g.used), mb(g.asked)]);
    let (released_ms, first_new_ms) = (r.released, r.first_new.map(|d| d.as_millis() as u64));
    let made = crate::resource::COPIES_MADE.load(Relaxed).saturating_sub(r.copies);
    let sent = crate::host::submissions().0.saturating_sub(r.sent_first);
    tracing::info!(
        out_before_mb = mb(r.out_before),
        out_mb,
        on_card_mb,
        asked_mb,
        budget_mb,
        views_let_go = r.shown,
        pool_kept_heaps = reused[0],
        pool_kept_mb = mb(reused[1]),
        pool_zeroed_ms = ?zeroed_ms.map(|ms| ms.round()),
        heaps_zeroed = zeros::heaps_zeroed(),
        reset_ms = r.began.elapsed().as_millis() as u64,
        ?released_ms,
        ?first_new_ms,
        made,
        sent,
        left_small_mb = left(Left::Small),
        left_read_only_mb = left(Left::ReadOnly),
        left_written_mb = left(Left::Written),
        "render size changed (LEONIDA_RESIZE_ROOM_FIRST): {}{}{}",
        if steps.is_empty() { "nothing to take off the card".to_owned() } else { steps.join("; ") },
        if r.not.is_empty() { "" } else { "; NOT: " },
        r.not.join("; ")
    );
}

/// The figures once the memory in use stands still: Windows frees what is
/// evicted a little after the call (30 ms measured), and a surface made before
/// that finds the card full. At least 20 ms, at most `longest`.
fn settled(now: impl Fn() -> Option<Group>, longest: Duration) -> Option<Group> {
    const STEP: Duration = Duration::from_millis(10);
    let began = Instant::now();
    let mut last: Option<Group> = None;
    let mut still = 0;
    loop {
        std::thread::sleep(STEP);
        let g = now();
        still = if g.is_some() && g.map(|g| g.used) == last.map(|l| l.used) { still + 1 } else { 0 };
        last = g;
        if still >= 2 || began.elapsed() >= longest {
            return last;
        }
    }
}

/// How long the card is looked at after a change, how often, and how long the
/// surfaces have to be made and the frames to come back first.
const LOOKED_FOR: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(2);
const FIRST: Duration = Duration::from_secs(6);
/// Frames slower than this are worth a reset more (15 a second).
const SLOW: Duration = Duration::from_millis(66);
/// Memory of the render targets' and the pool's priority over the bus that
/// makes frames slow (one part of the pool's heap, as the driver cuts it, is
/// 290 MB at the least; what is left at a good change is 30 to 60).
const OUT: u64 = 128 << 20;
/// Frame resets the layer asks for of its own after one change, at most: what
/// one did not cure, another did not either.
const AGAIN_MOST: u32 = 1;

struct After {
    changed: Instant,
    looked: Instant,
    frames: u32,
    /// Resets asked for since the player's change, and whether the last is
    /// still to come.
    again: u32,
    asked: bool,
}

static AFTER: Mutex<Option<After>> = Mutex::new(None);
static WATCHED: AtomicBool = AtomicBool::new(false);

/// A change was at `now`: a reset asked for here goes on with its count.
fn watch(now: Instant) {
    let mut g = AFTER.lock().unwrap_or_else(|e| e.into_inner());
    let again = g.as_ref().filter(|a| a.asked).map_or(0, |a| a.again);
    *g = Some(After { changed: now, looked: now, frames: 0, again, asked: false });
    WATCHED.store(true, Relaxed);
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// Look again later.
    Wait,
    /// All is well, or as well as it gets: said, and not looked at again.
    Done,
    /// The title's frame reset once more.
    Again,
}

/// What a look at the card is worth, `since` the change, at `frame` a frame,
/// after `again` resets of the layer's own.
fn verdict(since: Duration, frame: Duration, g: &Group, again: u32, may: bool) -> Verdict {
    if since < FIRST {
        return Verdict::Wait;
    }
    let out = g.demoted[3] + g.demoted[4];
    if out < OUT || since >= LOOKED_FOR {
        return Verdict::Done;
    }
    // Past the budget the same would come of it: what lets go of memory goes
    // on, and the look after this one may find room.
    if !may || again >= AGAIN_MOST || frame < SLOW || g.asked > g.budget {
        return Verdict::Wait;
    }
    Verdict::Again
}

/// At a frame's begin, for a while after a change.
fn look_after() {
    if !WATCHED.load(Relaxed) {
        return;
    }
    let mut guard = AFTER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(a) = guard.as_mut() else { return };
    a.frames += 1;
    let now = Instant::now();
    let looked = now.saturating_duration_since(a.looked);
    if looked < EVERY {
        return;
    }
    let frame = looked / a.frames;
    (a.looked, a.frames) = (now, 0);
    // SAFETY: a plain query of the live device.
    let group = crate::host::host_if_initialized().and_then(|h| crate::demoted::now(unsafe { h.device.GetAdapterLuid() }));
    let Some(g) = group else {
        (*guard, _) = (None, WATCHED.swap(false, Relaxed));
        return;
    };
    let since = now.saturating_duration_since(a.changed);
    // (A reset asked for and not come yet: nothing is judged meanwhile.)
    if a.asked && since < LOOKED_FOR {
        return;
    }
    let found = verdict(since, frame, &g, a.again, crate::perf_flags::resize_again());
    let mb = |b: u64| b >> 20;
    let [targets_out_mb, others_out_mb] =
        [mb(g.demoted[3] + g.demoted[4]), mb(g.demoted[0] + g.demoted[1] + g.demoted[2])];
    let (after_s, frame_ms) = (since.as_secs(), frame.as_millis() as u64);
    match found {
        Verdict::Wait => {}
        Verdict::Done => {
            tracing::info!(
                after_s,
                frame_ms,
                targets_out_mb,
                others_out_mb,
                asked_mb = mb(g.asked),
                budget_mb = mb(g.budget),
                resets_more = a.again,
                pool_copies_apart = ?crate::poolheap::own_copies(),
                "render size changed: what is in the PC's memory instead of the card's, a while after (pool_copies_apart: with memory of their own since the start; late, unlike, busy, refused)"
            );
            *guard = None;
            WATCHED.store(false, Relaxed);
        }
        Verdict::Again => {
            if crate::dlss::reset_again() {
                (a.asked, a.again) = (true, a.again + 1);
                tracing::info!(
                    after_s,
                    frame_ms,
                    targets_out_mb,
                    others_out_mb,
                    asked_mb = mb(g.asked),
                    budget_mb = mb(g.budget),
                    time = a.again,
                    "render size changed: targets stayed in the PC's memory and there is room now: the title makes them once more (LEONIDA_RESIZE_AGAIN)"
                );
            } else {
                a.again = AGAIN_MOST;
            }
        }
    }
}

#[cfg(test)]
mod series;

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;
    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn only_targets_with_memory_of_their_own_and_nothing_to_come_are_noted() {
        for flags in [1, 2, 4, 5] {
            assert_eq!(noted(false, false, 14 * MB, flags), Ok(()), "{flags:#x}");
            assert_eq!(noted(true, false, 14 * MB, flags), Err(None), "its heap goes");
            assert_eq!(noted(false, true, 14 * MB, flags), Err(Some(Left::Written)), "an upload may name it");
            assert_eq!(noted(false, false, MB - 1, flags), Err(Some(Left::Small)));
        }
        assert_eq!(noted(false, false, 14 * MB, 0), Err(Some(Left::ReadOnly)), "streamed and sampled textures");
    }

    #[test]
    fn the_past_pool_is_set_apart_and_put_back_whole() {
        let at = Instant::now();
        let mut g = Gone { heap_bytes: 939 * MB, texture_bytes: 980 * MB, layouts: vec![3], when: Some((at, at)), ..Default::default() };
        let pool = g.keep_pool();
        assert_eq!((g.heap_bytes, g.texture_bytes, g.layouts.len()), (0, 980 * MB, 0), "the released targets go all the same");
        assert_eq!((pool.heap_bytes, pool.texture_bytes, pool.when), (939 * MB, 0, None));
        g.put_back(pool);
        assert_eq!((g.heap_bytes, g.texture_bytes, g.layouts, g.when), (939 * MB, 980 * MB, vec![3], Some((at, at))));
    }

    #[test]
    #[ignore = "needs a D3D12 device"]
    fn a_pool_in_pieces_stays_for_a_larger_one_and_a_whole_one_goes_first() {
        let heap = a_heap(1);
        let of = |heaps: usize| {
            let mut past = Past::new(0, false, false);
            past.pool.heaps = vec![heap.clone(); heaps];
            past
        };
        assert!(of(1).goes_at_begin(true) && !of(1).goes_at_begin(false));
        assert!(!of(15).goes_at_begin(true) && !of(15).goes_at_begin(false));
        assert!(Past { out: true, ..of(15) }.goes_at_begin(false), "beside the card it would stay there");
        assert!(Past { kept: 1, ..of(15) }.goes_at_begin(false));
    }

    #[test]
    fn a_past_heap_serves_a_layout_it_holds_with_little_left_over() {
        for (has, needs) in [(939, 802), (939, 843), (939, 937), (939, 939), (1000, 800)] {
            assert!(serves(has * MB, needs * MB), "{has} for {needs}");
        }
        for (has, needs) in [(802, 937), (937, 1451), (1451, 937), (939, 700)] {
            assert!(!serves(has * MB, needs * MB), "{has} for {needs}");
        }
    }

    #[test]
    fn a_target_waits_for_the_card_only_for_much_and_the_pool_for_all() {
        for at in [At::Begin, At::Target] {
            assert!(!enough(at, WORTH - 1, 0) && enough(at, WORTH, 0), "{at:?}");
            assert!(!enough(at, 400 * MB, 940 * MB) && enough(at, 470 * MB, 940 * MB), "what left at the begin is room for them");
        }
        for at in [At::Pool, At::Frame] {
            assert!(enough(at, MB, 940 * MB), "{at:?}");
        }
    }

    #[test]
    fn a_larger_size_needs_what_was_measured_and_a_smaller_one_nothing_more() {
        // The pool and the targets of runs at 1440p.
        let sizes = [(0.5, 802 + 454), (0.58, 843 + 502), (2.0 / 3.0, 937 + 556), (1.0, 1451 + 850)];
        for (from, now) in sizes {
            for (to, next) in sizes {
                let more = needs(now * MB, from, to, 0, true) / MB;
                let measured = next.saturating_sub(now);
                assert!(more.abs_diff(measured) <= 50, "{from} to {to}: {more}, measured {measured}");
            }
        }
        assert_eq!(needs(0, 0.5, 1.0, 0, true), 0);
        // With those before still there, all of the next; and a feature of another kind.
        assert!(needs(1493 * MB, 2.0 / 3.0, 0.5, 0, false).abs_diff(1256 * MB) <= 50 * MB);
        assert_eq!(needs(1493 * MB, 0.6, 0.6, 400 * MB, true), 400 * MB);
    }

    #[test]
    fn room_is_what_the_budget_and_the_commit_leave() {
        // An 8 GB card and a 16 GB one in 4K, by what is left alone.
        assert!(has_room(200 * MB, 6430 * MB, 7020 * MB, None));
        assert!(!has_room(780 * MB, 6430 * MB, 7020 * MB, None));
        assert!(!has_room(900 * MB, 13_800 * MB, 14_600 * MB, Some(9000 * MB)));
        assert!(!has_room(200 * MB, 6430 * MB, 7020 * MB, Some(300 * MB)), "no commit left for it");
        assert!(has_room(0, 7300 * MB, 7020 * MB, Some(0)), "a smaller size only gives back");
    }

    #[test]
    fn what_is_still_shown_is_evicted_where_both_sizes_do_not_fit() {
        assert!(short(6400 * MB, 1500 * MB, 7100 * MB));
        assert!(!short(9000 * MB, 1900 * MB, 15_000 * MB));
        assert!(short(13_500 * MB, 1900 * MB, 15_000 * MB));
    }

    /// A heap of `mb` on a device of its own.
    fn a_heap(mb: u64) -> ID3D12Heap {
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12CreateDevice, ID3D12Device,
        };
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation on the default adapter.
        unsafe { D3D12CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0, &mut device) }.unwrap();
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: mb * MB,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
            ..Default::default()
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: a plain heap creation.
        unsafe { device.unwrap().CreateHeap(&desc, &mut heap) }.unwrap();
        heap.unwrap()
    }

    fn group(asked: u64, normal: u64, high: u64) -> Group {
        Group { budget: 7100 * MB, asked: asked * MB, used: 0, demoted: [0, 0, normal * MB, high * MB, 0] }
    }

    #[test]
    fn a_reset_more_is_asked_for_only_while_slow_with_targets_out_and_room() {
        let slow = Duration::from_millis(1400);
        let out = group(6450, 0, 512);
        assert_eq!(verdict(S(7), slow, &out, 0, true), Verdict::Again);
        assert_eq!(verdict(S(3), slow, &out, 0, true), Verdict::Wait, "the surfaces are still being made");
        assert_eq!(verdict(S(7), Duration::from_millis(40), &out, 0, true), Verdict::Wait, "frames are fine");
        assert_eq!(verdict(S(7), slow, &group(7300, 0, 512), 0, true), Verdict::Wait, "no room yet");
        assert_eq!(verdict(S(7), slow, &out, AGAIN_MOST, true), Verdict::Wait, "tried enough");
        assert_eq!(verdict(S(7), slow, &out, 0, false), Verdict::Wait, "turned off");
        assert_eq!(verdict(S(61), slow, &out, 0, true), Verdict::Done, "no longer after a change");
        assert_eq!(verdict(S(7), slow, &group(6450, 400, 0), 0, true), Verdict::Done, "streamed textures: not of a reset's making");
    }

    #[test]
    fn the_memory_is_waited_for_until_it_stands_still() {
        let used = std::cell::RefCell::new(vec![10u64, 10, 10, 60, 900]);
        let next = || {
            let mut u = used.borrow_mut();
            let used = if u.len() > 1 { u.pop().unwrap() } else { u[0] };
            Some(Group { used, ..Group::default() })
        };
        assert_eq!(settled(next, S(5)).map(|g| g.used), Some(10));
        assert_eq!(settled(|| None, Duration::from_millis(30)), None, "no figures: the longest wait, no more");
    }

    /// On the card: what is evicted no longer counts as in use, each object is
    /// named once however often it was noted, and it can be let go of evicted.
    #[test]
    #[ignore = "needs a D3D12 device"]
    fn what_was_noted_is_off_the_card_and_goes_evicted() {
        use windows::Win32::Graphics::Direct3D12::ID3D12Device;
        let heap = a_heap(256);
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain query of a live heap.
        unsafe { heap.GetDevice(&mut device) }.unwrap();
        let device = device.unwrap();
        // SAFETY: a plain query.
        let adapter = unsafe { device.GetAdapterLuid() };
        let figures = || settled(|| crate::demoted::now(adapter), S(1)).unwrap();
        let before = figures();
        // Something else holds it: named once, and evicted.
        let g = Gone { heaps: vec![heap.clone(), heap.clone()], heap_bytes: 256 * MB, ..Default::default() };
        let (destroyed, held) = destroy(g);
        assert_eq!((destroyed, held.len(), held[0].1), (0, 1, 256 * MB));
        // SAFETY: a heap nothing uses.
        unsafe { device.Evict(&[Some(held[0].0.clone())]) }.unwrap();
        let after = figures();
        assert!(before.asked >= after.asked + 256 * MB, "{before:?} {after:?}");
        drop(held);
        // Nothing does: gone, its commit with it.
        // SAFETY: as above.
        unsafe { device.MakeResident(&[Some(heap.cast::<ID3D12Pageable>().unwrap())]) }.unwrap();
        let commit = crate::ram::commit_free().unwrap();
        let (destroyed, held) = destroy(Gone { heaps: vec![heap], heap_bytes: 256 * MB, ..Default::default() });
        assert_eq!((destroyed, held.len()), (256 * MB, 0));
        let after = figures();
        assert!(before.asked >= after.asked + 256 * MB, "{before:?} {after:?}");
        eprintln!("commit given back: {} MB", (crate::ram::commit_free().unwrap() as i64 - commit as i64) >> 20);
    }

    /// On the card: a view slot goes on showing a target the title released. It
    /// lets it go as a frame reset begins, and the target is destroyed there.
    #[test]
    #[ignore = "needs a D3D12 device and its own process"]
    fn a_target_a_slot_still_shows_is_destroyed_as_the_reset_begins() {
        let heap: &'static _ = Box::leak(crate::descriptor::test_view_heap());
        crate::descriptor::test_shader_visible(heap);
        let slots = heap.host().expect("a host heap");
        // (Nothing is read there: a target's bytes come from the card.)
        let memory = vec![0u8; 1 << 16];
        let (this, _) = crate::resource::test_texture(memory.as_ptr() as u64, [8192, 4096], 28, 5);
        let mut record = [0u64; 4];
        let handle = record.as_mut_ptr() as u64;
        crate::descriptor::create_srv(std::ptr::null(), this, std::ptr::null(), handle);
        assert!(crate::resource::host_resource(this).is_some());
        slots.mirror(2, handle, true);
        assert!(slots.keeps(2));
        crate::resource::test_texture_ends(this);
        assert!(slots.keeps(2), "it lives on in the slot");
        PLACED.store(1, Relaxed);
        reset_begins(true);
        assert!(!slots.keeps(2));
        let steps = reset().as_ref().unwrap().steps.join("; ");
        assert!(steps.contains("at its begin: 1 textures of 128 MB, 128 MB destroyed, 0 evicted, 0 left"), "{steps}");
        frame_begins();
    }

    /// On the card, with the layer's own queues: a frame reset's steps. What was
    /// noted is evicted once every queue is at rest, a target made after it is on
    /// the card, the queues go on after, and what was evicted goes.
    #[test]
    #[ignore = "needs a D3D12 device and the layer's host"]
    fn the_surfaces_before_leave_the_card_first_and_the_queues_go_on() {
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC,
            D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_STATE_COMMON,
        };
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC};
        let host = crate::host::host().expect("a D3D12 device");
        let target = || {
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 2560,
                Height: 1440,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                ..Default::default()
            };
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: a plain creation.
            unsafe {
                host.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
            }
            .unwrap();
            made.unwrap()
        };
        // SAFETY: a plain query.
        let adapter = unsafe { host.device.GetAdapterLuid() };
        let figures = || settled(|| crate::demoted::now(adapter), S(1)).unwrap();
        let old: Vec<ID3D12Resource> = (0..20).map(|_| target()).collect();
        // (As on a card with no room for both sizes.)
        SHORT_OF_ROOM.store(true, Relaxed);
        let full = figures();
        // The start's reset is none; one after frames were begun is.
        reset_begins(false);
        assert!(!OPEN.load(Relaxed));
        PLACED.store(1, Relaxed);
        for texture in &old[..5] {
            released(texture, false, false, 28 * MB, 1);
        }
        reset_begins(false);
        released(&old[5], false, false, 28 * MB, 1);
        before_new(false);
        assert!(ANY.load(Relaxed), "28 MB are not worth a wait before a target");
        for texture in &old[6..] {
            released(texture, false, false, 28 * MB, 1);
        }
        before_new(false);
        assert!(!ANY.load(Relaxed));
        let empty = figures();
        assert!(empty.asked + 500 * MB <= full.asked, "{full:?} {empty:?}");
        let new: Vec<ID3D12Resource> = (0..20).map(|_| target()).collect();
        before_new(false);
        let after = figures();
        assert!(after.used >= empty.used + 500 * MB && after.demoted[3] == 0, "{empty:?} {after:?}");
        {
            let guard = reset();
            let r = guard.as_ref().unwrap();
            assert_eq!(r.steps.len(), 2, "nothing more was released: {:?}", r.steps);
            assert!(r.steps[0].contains("at its begin: 5 textures of 140 MB, 0 MB destroyed, 140 evicted"), "{}", r.steps[0]);
            assert!(r.steps[1].contains("before a new surface: 15 textures of 420 MB, 0 MB destroyed, 420 evicted"), "{}", r.steps[1]);
            assert!(r.first_new.is_some() && r.not.is_empty() && !r.late);
            let (first, last) = r.released.unwrap();
            assert!(first <= 0 && last >= 0, "released before and after its first step: {first} {last}");
        }
        // The past pool's heap: taken by a layout it serves, evicted for another.
        let desc = |mb: u64| D3D12_HEAP_DESC {
            SizeInBytes: mb * MB,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: 64 << 10,
            ..Default::default()
        };
        let heap = |mb: u64| {
            let mut heap: Option<ID3D12Heap> = None;
            // SAFETY: a plain heap creation.
            unsafe { host.device.CreateHeap(&desc(mb), &mut heap) }.unwrap();
            heap.unwrap()
        };
        assert!(!past().out, "nothing of this test's is beside the card");
        let past_one = heap(128);
        pool_over(9, &[past_one.clone()], 128 * MB);
        before_new(true);
        assert!(!past_too_small(110 * MB) && past_too_small(64 * MB) && past_too_small(192 * MB));
        past().out = true;
        assert!(past_too_small(110 * MB), "beside the card it would stay there");
        past().out = false;
        assert_eq!(past_heap(&desc(110)).map(|h| h.as_raw()), Some(past_one.as_raw()), "its memory stays");
        assert!(past_heap(&desc(110)).is_none(), "once");
        let full = figures();
        pool_over(10, &[past_one.clone()], 128 * MB);
        before_new(true);
        assert!(past_heap(&desc(192)).is_none(), "too small for it");
        let after = figures();
        assert!(after.asked + 120 * MB <= full.asked, "{full:?} {after:?}");
        assert_eq!(past().reused, [1, 128 * MB]);
        let steps = past().steps.join("; ");
        assert!(steps.contains("the past pool's 128 MB, 0 MB destroyed, 128 evicted"), "{steps}");
        frame_begins();
        assert!(!past_too_small(64 * MB), "no frame reset any more");
        assert!(!OPEN.load(Relaxed) && WATCHED.load(Relaxed), "said, and looked at for a while after");
        // The queues are given work and come to its end as before.
        let started = crate::host::submissions().0;
        assert_eq!(crate::host::sendprep::idle(S(5), started, |_| 7), Ok(7));
        assert_eq!(crate::host::sendprep::idle(S(5), started + 1, |_| 7), Err(crate::host::sendprep::Busy::Moved));
        drop((old, new));
        SHORT_OF_ROOM.store(false, Relaxed);
        assert_eq!(crate::host::sendprep::idle(S(5), started, |_| 7), Ok(7));
        // SAFETY: a plain query.
        unsafe { host.device.GetDeviceRemovedReason() }.unwrap();
    }
}
