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
//! priority, a reservation, heaps of 64 MB in place of large ones, or room made
//! and filled again. Only surfaces *made* while there is room are on the card:
//! with the old ones evicted before the new ones were made, 0 to 120 MB were
//! over the bus after each of four changes in a row.
//!
//! **What is done.** The title releases an object, and its host copy is noted,
//! with the depth twins of it ([`released`]). Its frame reset begins
//! ([`reset_begins`]); from there to the first frame its render thread begins
//! after it ([`frame_begins`]), whatever was noted is evicted right before a new
//! surface is made ([`before_new`]: a target, or anything in the alias pool,
//! whose past heaps are noted then), and what was released since at the frame's
//! begin. So it does not matter in which order the reset releases and makes: a
//! run of the title makes 109 of the next size's copies, and with them its
//! pool's heap, before it begins a frame.
//!
//! **Why nothing reads what is evicted.** Only what the title released is
//! touched: by its own rule no list of its own that has not finished names it,
//! and the memory it had there is no longer its. The card is idle at that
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
//! they were before this.
//!
//! **If some stay in the PC's memory all the same** (the new size is larger, a
//! streamed texture was quicker), making them again is the only cure, and the
//! title's frame reset is what makes them again: it is asked for once more
//! ([`verdict`]; `LEONIDA_RESIZE_AGAIN`, on by default), only while frames are
//! slow, only with room for all of it, and once.

use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool, AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{D3D12_HEAP_DESC, ID3D12Heap, ID3D12Pageable, ID3D12Resource};
use windows::core::Interface;

use crate::demoted::Group;

/// The least bytes of a released texture worth evicting by name.
const LEAST: u64 = 1 << 20;

/// What the title released since the last frame began or the last eviction: its
/// host copies' own memory, with its bytes, and the past pool's heaps.
#[derive(Default)]
struct Gone {
    textures: Vec<ID3D12Resource>,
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
            g.textures.push(texture.clone());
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

/// Whether there is no room for the surfaces of both sizes: `gone` bytes are
/// counted in `used`, and about as many are to be made. Always so on an 8 GB
/// card ([`crate::cardmem::tight_budget`]), whose streaming fills what is free.
fn short(tight: bool, used: u64, gone: u64, budget: u64) -> bool {
    tight || used.saturating_add(gone) > budget
}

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
    /// When the first new surface was asked for.
    first_new: Option<Duration>,
    /// When the first and the last texture noted were released, before (less
    /// than nought) or after it began, in milliseconds.
    released: Option<(i64, i64)>,
    /// What was evicted, in words.
    steps: Vec<String>,
    /// Why some of it was not.
    not: Vec<String>,
    /// There was no need: the card has room for both sizes.
    roomy: bool,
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
            first_new: None,
            released: None,
            steps: Vec::new(),
            not: Vec::new(),
            roomy: false,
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

/// The title's frame reset sets its sizes, the first thing it makes again
/// (`crate::dlss::resetting`). The start's, before a frame, is none.
pub(crate) fn reset_begins() {
    if PLACED.load(Relaxed) == 0 || !crate::perf_flags::resize_room_first() {
        return;
    }
    let r = Reset::new();
    let was = std::mem::replace(&mut *past(), Past { pool: Gone::new(), kept: 0, sent: r.sent, steps: Vec::new(), reused: 0, again: 0 });
    *reset() = Some(r);
    OPEN.store(true, Release);
    drop(was);
}

/// A surface is about to be made: a target, or a copy in the alias pool. Under
/// that texture's own lock at most.
#[inline]
pub(crate) fn before_new() {
    if OPEN.load(Acquire) {
        let mut guard = reset();
        if let Some(r) = guard.as_mut() {
            let since = r.began.elapsed();
            r.first_new.get_or_insert(since);
            if !r.late {
                make_room(r, true);
            }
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
        make_room(&mut r, false);
        say(&r);
        if !r.roomy {
            watch(Instant::now());
        }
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
const FREED: Duration = Duration::from_millis(120);
/// An eviction worth waiting for the memory to be free.
const WORTH: u64 = 64 << 20;

/// Evicts the textures noted, and sets the past pool's heaps apart for the next
/// layout ([`PAST`]); at the frame's begin, the heaps no layout asked for too.
fn make_room(r: &mut Reset, before_new: bool) {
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
        if g.texture_bytes > 0 {
            match evict(g, &mut r.sent) {
                Ok(Some(taken)) => r.steps.push(taken.step(r.began, if before_new { "before a new surface" } else { "at the frame's begin" })),
                Ok(None) => r.roomy = r.steps.is_empty(),
                Err((g, why)) if before_new && why == LATE => {
                    r.late = true;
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
    past().kept = kept;
    if !before_new {
        let pool = std::mem::take(&mut past().pool);
        if pool.heap_bytes > 0 {
            if kept > 0 && !pool_whatever() {
                r.not.push(format!("the past pool, {} MB: the title kept {kept} of its objects", pool.heap_bytes >> 20));
            } else {
                match evict(pool, &mut r.sent) {
                    Ok(Some(taken)) => r.steps.push(taken.step(r.began, "at the frame's begin, no layout having asked for it")),
                    Ok(None) => r.roomy = r.steps.is_empty(),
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

/// One eviction, for the line on the reset.
struct Taken {
    began: Instant,
    pool: u64,
    textures: usize,
    texture_bytes: u64,
    /// Until the card was found idle and the call had returned, and until the
    /// memory was free by the kernel's count.
    took: Duration,
    freed: Duration,
}

impl Taken {
    fn step(&self, reset: Instant, when: &str) -> String {
        let pool = if self.pool > 0 { format!("the past pool's {} MB", self.pool >> 20) } else { String::new() };
        let textures = if self.textures > 0 { format!("{} textures of {} MB", self.textures, self.texture_bytes >> 20) } else { String::new() };
        format!(
            "at {} ms, {when}: {pool}{textures} evicted (idle in {} ms, free after {} ms)",
            self.began.saturating_duration_since(reset).as_millis(),
            self.took.as_millis(),
            self.freed.as_millis()
        )
    }
}

const LATE: &str = "the card was not idle in time";

/// Evicts `g` with the card idle. `Ok(None)`: no need, the card has room for
/// both sizes. `Err`: `g` again, and why not. Takes no lock of the layer's that
/// is held for long, and waits no longer than [`IDLE`] and [`FREED`].
fn evict(g: Gone, sent: &mut u64) -> Result<Option<Taken>, (Gone, String)> {
    let bytes = g.texture_bytes + g.heap_bytes;
    let (Some(host), Some(figures)) = (crate::host::host_if_initialized(), crate::cardmem::figures()) else { return Ok(None) };
    if !short(crate::cardmem::tight_budget(), figures.used, bytes, figures.system) {
        return Ok(None);
    }
    let began = Instant::now();
    let objects = evictable(&g);
    let done = idle(sent, |device| {
        // SAFETY: live objects of this device, which nothing on a queue names:
        // every queue is at its end and nothing is sent meanwhile.
        unsafe { device.Evict(&objects) }
    });
    let took = began.elapsed();
    match done {
        Some(Ok(())) => {
            if bytes >= WORTH {
                // SAFETY: a plain query of the live device.
                let adapter = unsafe { host.device.GetAdapterLuid() };
                settled(|| crate::demoted::now(adapter), FREED);
            }
            Ok(Some(Taken {
                began,
                pool: g.heap_bytes,
                textures: g.textures.len(),
                texture_bytes: g.texture_bytes,
                took,
                freed: began.elapsed().saturating_sub(took),
            }))
        }
        Some(Err(e)) => Err((g, format!("{} MB: refused by the host: {e}", bytes >> 20))),
        None => Err((g, LATE.to_owned())),
    }
}

/// The past pool's heaps while the reset runs, until the next layout is made.
/// Its lock is taken last: the alias pool's own is held when the next layout
/// asks ([`past_heap`], [`on_card`]).
struct Past {
    pool: Gone,
    /// Its objects the title had not released when last asked.
    kept: usize,
    /// The submissions started, as last looked at.
    sent: u64,
    /// What was done, for the reset's line.
    steps: Vec<String>,
    /// Kept for the next layout, and heaps made again to be on the card.
    reused: u64,
    again: u32,
}

static PAST: Mutex<Past> = Mutex::new(Past { pool: Gone::new(), kept: 0, sent: 0, steps: Vec::new(), reused: 0, again: 0 });

fn past() -> std::sync::MutexGuard<'static, Past> {
    PAST.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a past heap of `has` bytes serves a layout of `needs`: it holds it,
/// and a quarter more at most is left over. (A pool made at 0.67 of the output
/// serves every smaller size; one made at the output's own does not stay.)
fn serves(has: u64, needs: u64) -> bool {
    has >= needs && has - needs <= needs / 4
}

/// A past heap of the pool for the layout being made at a frame reset, whose
/// heap is to be as `desc` says: its memory is on the card and stays there,
/// where a new heap may be put in the PC's memory by Windows while the past one
/// is on its way out. `None`: none serves, and those there are have left the
/// card.
///
/// Its bytes are what the past layout left. The pool's members share memory
/// within a frame as it is: each finds another's bytes in its own at its first
/// use, and the title begins them all by a clear or a discard. The past members
/// that slots still show lie there too: nothing reads them (module comment).
pub(crate) fn past_heap(desc: &D3D12_HEAP_DESC) -> Option<ID3D12Heap> {
    if !OPEN.load(Acquire) {
        return None;
    }
    let mut past = past();
    if past.pool.heaps.is_empty() || (past.kept > 0 && !pool_whatever()) {
        return None;
    }
    let mut sent = past.sent;
    let began = Instant::now();
    let found = if past.kept == 0 && crate::perf_flags::resize_keep_pool() {
        past.pool.heaps.iter().position(|heap| {
            // SAFETY: a plain query of a live heap.
            let has = unsafe { heap.GetDesc() };
            serves(has.SizeInBytes, desc.SizeInBytes)
                && has.Flags == desc.Flags
                && has.Alignment % desc.Alignment.max(1) == 0
                && has.Properties.Type == desc.Properties.Type
        })
    } else {
        None
    };
    // (With the card idle, as for an eviction: nothing sent before reads it.)
    let idle_now = found.is_some() && idle(&mut sent, |_| ()).is_some();
    let heap = found.filter(|_| idle_now).map(|at| past.pool.heaps.swap_remove(at));
    if let Some(heap) = &heap {
        let has = crate::poolheap::heap_size(heap);
        past.reused += has;
        past.pool.heap_bytes = past.pool.heap_bytes.saturating_sub(has);
        past.steps.push(format!("the past pool's heap of {} MB taken for the next's {} MB", has >> 20, desc.SizeInBytes >> 20));
    }
    if !past.pool.heaps.is_empty() {
        let rest = std::mem::take(&mut past.pool);
        match evict(rest, &mut sent) {
            Ok(Some(taken)) => past.steps.push(taken.step(began, "before the next pool's heap")),
            Ok(None) => {}
            Err((_, why)) => past.steps.push(format!("the past pool NOT evicted: {why}")),
        }
    }
    past.sent = sent;
    heap
}

/// `make`'s heap of `bytes`, made again while Windows puts it in the PC's
/// memory, at a frame reset only: what is evicted leaves the card's memory only
/// as others ask for it, and a heap that asks for much of it at once may be put
/// beside the card instead, for its life.
pub(crate) fn on_card<T>(bytes: u64, mut make: impl FnMut() -> Option<T>) -> Option<T> {
    /// A part of it beside the card that is worth another try.
    const PART: u64 = 32 << 20;
    const TRIES: u32 = 8;
    const PAUSE: Duration = Duration::from_millis(40);
    if !OPEN.load(Acquire) {
        return make();
    }
    let host = crate::host::host_if_initialized();
    // SAFETY: a plain query of the live device.
    let adapter = host.map(|h| unsafe { h.device.GetAdapterLuid() });
    let out = || adapter.and_then(crate::demoted::now).map(|g| (g.all(), g.budget.saturating_sub(g.asked)));
    let mut tries = 0u32;
    let made = until(TRIES, PAUSE, || {
        let before = out();
        let made = make()?;
        tries += 1;
        // Only where it is worth it: with no room for it, another would be too.
        let beside = match (before, out()) {
            (Some((before, room)), Some((after, _))) => room >= bytes && after >= before + PART,
            _ => false,
        };
        Some((made, beside))
    });
    past().again += u32::saturating_sub(tries, 1);
    made
}

/// What `make` made, made again up to `tries` times in all while it says that it
/// lies beside the card; each let go of before the next.
fn until<T>(tries: u32, pause: Duration, mut make: impl FnMut() -> Option<(T, bool)>) -> Option<T> {
    for left in (0..tries).rev() {
        let (made, beside) = make()?;
        if !beside || left == 0 {
            return Some(made);
        }
        drop(made);
        std::thread::sleep(pause);
    }
    None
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
/// `None`: not within [`IDLE`].
fn idle<T>(sent: &mut u64, work: impl FnOnce(&windows::Win32::Graphics::Direct3D12::ID3D12Device) -> T) -> Option<T> {
    const QUIET: Duration = Duration::from_millis(20);
    let began = Instant::now();
    let mut work = Some(work);
    while began.elapsed() < IDLE {
        let now = crate::host::submissions().0;
        if now != *sent {
            *sent = now;
            std::thread::sleep(QUIET);
            continue;
        }
        let left = IDLE.saturating_sub(began.elapsed());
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
    if r.roomy {
        tracing::info!(
            used_mb = figures.map_or(0, |f| mb(f.used)),
            budget_mb,
            "render size changed: room for the surfaces of both sizes, those of the size before go as they are let go of"
        );
        return;
    }
    let (steps, reused, made_again) = {
        let mut past = past();
        (std::mem::take(&mut past.steps), std::mem::take(&mut past.reused), std::mem::take(&mut past.again))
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
        out_mb,
        on_card_mb,
        asked_mb,
        budget_mb,
        pool_kept_mb = mb(reused),
        pool_made_again = made_again,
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

/// What is evicted, each once.
fn evictable(g: &Gone) -> Vec<Option<ID3D12Pageable>> {
    let mut seen = std::collections::HashSet::new();
    let heaps = g.heaps.iter().filter_map(|h| h.cast::<ID3D12Pageable>().ok());
    let textures = g.textures.iter().filter_map(|t| t.cast::<ID3D12Pageable>().ok());
    heaps.chain(textures).filter(|p| seen.insert(p.as_raw() as usize)).map(Some).collect()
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
    fn a_past_heap_serves_a_layout_it_holds_with_little_left_over() {
        for (has, needs) in [(939, 802), (939, 843), (939, 937), (939, 939), (1000, 800)] {
            assert!(serves(has * MB, needs * MB), "{has} for {needs}");
        }
        for (has, needs) in [(802, 937), (937, 1451), (1451, 937), (939, 700)] {
            assert!(!serves(has * MB, needs * MB), "{has} for {needs}");
        }
    }

    #[test]
    fn what_lies_beside_the_card_is_made_again_a_few_times_each_let_go_of_first() {
        let alive = std::rc::Rc::new(());
        let mut n = 0;
        let made = until(8, Duration::ZERO, || {
            assert_eq!(std::rc::Rc::strong_count(&alive), 1, "the one before is gone");
            n += 1;
            Some(((n, alive.clone()), n < 3))
        });
        assert_eq!(made.map(|m| m.0), Some(3));
        let mut n = 0;
        assert_eq!(until(4, Duration::ZERO, || { n += 1; Some((n, true)) }), Some(4), "the last is kept all the same");
        assert_eq!(until(4, Duration::ZERO, || None::<(u32, bool)>), None, "refused by the host");
        assert_eq!(on_card(MB, || Some(7)), Some(7), "outside a reset: made once");
    }

    #[test]
    fn room_is_made_on_a_small_card_and_where_both_sizes_do_not_fit() {
        assert!(short(true, 6400 * MB, 100 * MB, 7100 * MB));
        assert!(!short(false, 9000 * MB, 1900 * MB, 15000 * MB));
        assert!(short(false, 13500 * MB, 1900 * MB, 15000 * MB));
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
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT,
            D3D12CreateDevice, ID3D12Device,
        };
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation on the default adapter.
        unsafe { D3D12CreateDevice(None, windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0, &mut device) }.unwrap();
        let device = device.unwrap();
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: 256 * MB,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
            ..Default::default()
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: a plain heap creation.
        unsafe { device.CreateHeap(&desc, &mut heap) }.unwrap();
        let heap = heap.unwrap();
        let g = Gone { heaps: vec![heap.clone(), heap], heap_bytes: 256 * MB, ..Default::default() };
        let objects = evictable(&g);
        assert_eq!(objects.len(), 1);
        // SAFETY: a plain query; then a heap nothing uses.
        let adapter = unsafe { device.GetAdapterLuid() };
        let before = settled(|| crate::demoted::now(adapter), S(1)).unwrap();
        // SAFETY: as above.
        unsafe { device.Evict(&objects) }.unwrap();
        let after = settled(|| crate::demoted::now(adapter), S(1)).unwrap();
        assert!(before.asked >= after.asked + 256 * MB, "{before:?} {after:?}");
        drop((objects, g));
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
        let full = figures();
        // The start's reset is none; one after frames were begun is.
        reset_begins();
        assert!(!OPEN.load(Relaxed));
        PLACED.store(1, Relaxed);
        for texture in &old[..5] {
            released(texture, false, false, 28 * MB, 1);
        }
        reset_begins();
        for texture in &old[5..] {
            released(texture, false, false, 28 * MB, 1);
        }
        assert!(ANY.load(Relaxed));
        before_new();
        assert!(!ANY.load(Relaxed));
        let empty = figures();
        assert!(empty.asked + 500 * MB <= full.asked, "{full:?} {empty:?}");
        let new: Vec<ID3D12Resource> = (0..20).map(|_| target()).collect();
        before_new();
        let after = figures();
        assert!(after.used >= empty.used + 500 * MB && after.demoted[3] == 0, "{empty:?} {after:?}");
        {
            let guard = reset();
            let r = guard.as_ref().unwrap();
            assert_eq!(r.steps.len(), 1, "once: nothing more was released: {:?}", r.steps);
            assert!(r.steps[0].contains("before a new surface: 20 textures of 560 MB evicted"), "{}", r.steps[0]);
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
        let past_one = heap(128);
        pool_over(9, &[past_one.clone()], 128 * MB);
        before_new();
        assert_eq!(past_heap(&desc(110)).map(|h| h.as_raw()), Some(past_one.as_raw()), "its memory stays");
        assert!(past_heap(&desc(110)).is_none(), "once");
        let full = figures();
        pool_over(10, &[past_one.clone()], 128 * MB);
        before_new();
        assert!(past_heap(&desc(192)).is_none(), "too small for it");
        let after = figures();
        assert!(after.asked + 120 * MB <= full.asked, "{full:?} {after:?}");
        assert!(on_card(192 * MB, || Some(heap(192))).is_some());
        let steps = past().steps.join("; ");
        assert!(steps.contains("128 MB taken for the next's 110 MB") && steps.contains("the past pool's 128 MB evicted"), "{steps}");
        frame_begins();
        assert!(!OPEN.load(Relaxed) && WATCHED.load(Relaxed), "said, and looked at for a while after");
        // The queues are given work and come to its end as before.
        let started = crate::host::submissions().0;
        assert_eq!(crate::host::sendprep::idle(S(5), started, |_| 7), Ok(7));
        assert_eq!(crate::host::sendprep::idle(S(5), started + 1, |_| 7), Err(crate::host::sendprep::Busy::Moved));
        drop((old, new));
        assert_eq!(crate::host::sendprep::idle(S(5), started, |_| 7), Ok(7));
        // SAFETY: a plain query.
        unsafe { host.device.GetDeviceRemovedReason() }.unwrap();
    }
}
