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
//! **What is done.** The title releases an object, and its host copy is noted
//! ([`released`]); it reserves its pool anew, which says that a frame reset ran
//! ([`crate::regions::pool_placements`]). At the first frame its render thread
//! begins after that ([`frame_begins`]) no list of the new frame is recorded, so
//! no new surface has a host copy yet (they are made at their first use). There
//! the card is waited for, once ([`crate::host::sendprep::at_rest`]), and the
//! noted textures and the past pool's heaps are evicted together.
//!
//! **Why nothing reads what is evicted.** Only what the title released is
//! touched: by its own rule no list of its own that has not finished names it,
//! and the memory it had there is no longer its. The lists sent before have
//! finished, by the fences of every queue. The slots and staged views that still
//! show such a texture keep it alive, not in use: they go as before, a few
//! frames later. A texture with an upload of the layer's still to come is left
//! alone, and the past pool's heap is where the title kept an object of it
//! ([`leave_pool`]).
//!
//! **If some stay in the PC's memory all the same** (the new size is larger, a
//! streamed texture was quicker), making them again is the only cure, and the
//! title's frame reset is what makes them again: it is asked for once more
//! ([`verdict`]; `LEONIDA_RESIZE_AGAIN`, on by default), only while frames are
//! slow, only with room for all of it, at most [`AGAIN_MOST`] times.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{ID3D12Heap, ID3D12Pageable, ID3D12Resource};
use windows::core::Interface;

use crate::demoted::Group;

/// The least bytes of a released texture worth evicting by name.
const LEAST: u64 = 1 << 20;

/// What the title released since the last frame began: its host copies' own
/// memory, with its bytes, and the past pool's heaps.
#[derive(Default)]
struct Gone {
    textures: Vec<ID3D12Resource>,
    texture_bytes: u64,
    heaps: Vec<ID3D12Heap>,
    heap_bytes: u64,
    /// The numbers of the past pool's layouts (`crate::poolheap`).
    layouts: Vec<u64>,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Gone {}

static GONE: Mutex<Gone> =
    Mutex::new(Gone { textures: Vec::new(), texture_bytes: 0, heaps: Vec::new(), heap_bytes: 0, layouts: Vec::new() });
/// Whether [`GONE`] holds anything, for a frame's begin that has nothing to do.
static ANY: AtomicBool = AtomicBool::new(false);

fn gone() -> std::sync::MutexGuard<'static, Gone> {
    GONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a texture the title released is noted: a target, a depth buffer or
/// a texture shaders write (`flags`), with memory of its own (one of the alias
/// pool's, `pooled`, goes with its heap) and no upload of the layer's to come
/// (`written`: the title fills or wrote it by a lock).
fn noted(pooled: bool, written: bool, bytes: u64, flags: u32) -> bool {
    !pooled && !written && bytes >= LEAST && flags & 7 != 0
}

/// The title released a texture whose host copy is `texture`.
pub(crate) fn released(texture: &ID3D12Resource, pooled: bool, written: bool, bytes: u64, flags: u32) {
    if !noted(pooled, written, bytes, flags) || !crate::perf_flags::resize_room_first() {
        return;
    }
    let mut g = gone();
    g.textures.push(texture.clone());
    g.texture_bytes += bytes;
    ANY.store(true, Relaxed);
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
    ANY.store(true, Relaxed);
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

/// The host copies of title textures made as the title's frame reset began to
/// make its own again.
static MADE: AtomicU64 = AtomicU64::new(0);

/// The title's frame reset sets its sizes, the first thing it makes again
/// (`crate::dlss::resetting`).
pub(crate) fn reset_begins() {
    MADE.store(crate::resource::COPIES_MADE.load(Relaxed), Relaxed);
}

/// The title's render thread begins a frame: after its frame reset, before a
/// list of the frame is recorded. No lock of the layer's is held.
pub(crate) fn frame_begins() {
    if placed_anew(crate::regions::pool_placements()) {
        if crate::perf_flags::resize_room_first() {
            // The past pool. (Noted before this: a copy was asked of the next
            // one already, whose heap was then made beside the past one.)
            let pool_early = !gone().heaps.is_empty();
            crate::poolheap::trim_layouts();
            ANY.store(false, Relaxed);
            let mut g = std::mem::take(&mut *gone());
            let kept = crate::poolheap::unreleased(&g.layouts);
            if kept > 0 {
                leave_pool(&mut g, kept, pool_whatever());
            }
            make_room(g, pool_early);
        }
    } else if ANY.swap(false, Relaxed) {
        // No frame reset: they go as they always did.
        drop(std::mem::take(&mut *gone()));
    }
    look_after();
}

/// `LEONIDA_RESIZE_ROOM_FIRST=all`: the past pool leaves the card although the
/// title kept objects of it ([`leave_pool`]).
fn pool_whatever() -> bool {
    std::env::var("LEONIDA_RESIZE_ROOM_FIRST").is_ok_and(|v| v.trim().eq_ignore_ascii_case("all"))
}

/// The title still holds `kept` objects of the past pool. Their memory is no
/// longer the title's, but that no list names them is then not said by their
/// release: the pool's heap stays as it is, unless asked otherwise.
fn leave_pool(g: &mut Gone, kept: usize, whatever: bool) {
    tracing::info!(
        kept,
        pool_mb = g.heap_bytes >> 20,
        leaves = whatever,
        "render size changed: the title has not released every object of the past alias pool (leaves: its heap is taken off the card all the same, LEONIDA_RESIZE_ROOM_FIRST=all)"
    );
    if !whatever {
        g.heaps.clear();
        g.heap_bytes = 0;
    }
}

/// The longest wait for the card's queues once what was sent has landed, and
/// for the memory to be free.
const REST: Duration = Duration::from_millis(500);
const FREED: Duration = Duration::from_millis(120);

fn make_room(g: Gone, pool_early: bool) {
    let bytes = g.texture_bytes + g.heap_bytes;
    let (Some(host), Some(figures)) = (crate::host::host_if_initialized(), crate::cardmem::figures()) else { return };
    if bytes == 0 {
        return;
    }
    if !short(crate::cardmem::tight_budget(), figures.used, bytes, figures.system) {
        tracing::info!(
            mb = bytes >> 20,
            used_mb = figures.used >> 20,
            budget_mb = figures.system >> 20,
            "render size changed: room for the surfaces of both sizes, those of the size before go as they are let go of"
        );
        return;
    }
    watch(Instant::now());
    let objects = evictable(&g);
    let done = at_rest(|device| {
        // SAFETY: live objects of this device, which no list on a queue names:
        // every queue is at rest and stays so under the submission lock.
        unsafe { device.Evict(&objects) }
    });
    // What the reset made before the frame's begin was made beside them.
    let made_before = crate::resource::COPIES_MADE.load(Relaxed).saturating_sub(MADE.load(Relaxed));
    let mb = |b: u64| b >> 20;
    let (pool_mb, targets, targets_mb) = (mb(g.heap_bytes), g.textures.len(), mb(g.texture_bytes));
    let waited_ms = match done {
        Some((Ok(()), waited)) => waited.as_millis() as u64,
        Some((Err(e), _)) => {
            tracing::warn!(pool_mb, targets, targets_mb, error = %e, "render size changed: the host refused to take the surfaces of the size before off the card");
            return;
        }
        None => {
            tracing::warn!(pool_mb, targets, targets_mb, "render size changed: the card's queues were not at rest in time, the surfaces of the size before stay until they are let go of");
            return;
        }
    };
    let freeing = Instant::now();
    // SAFETY: a plain query of the live device.
    let adapter = unsafe { host.device.GetAdapterLuid() };
    let after = settled(|| crate::demoted::now(adapter), FREED);
    drop(g);
    tracing::info!(
        pool_mb,
        targets,
        targets_mb,
        waited_ms,
        freed_ms = freeing.elapsed().as_millis() as u64,
        on_card_mb = after.map_or(0, |a| mb(a.used)),
        budget_mb = mb(figures.system),
        pool_early,
        made_before,
        "render size changed: the surfaces of the size before are off the card, before those of the next are made (LEONIDA_RESIZE_ROOM_FIRST)"
    );
}

/// Runs `work` with the card at rest ([`crate::host::sendprep::at_rest`]) and
/// the title's submit thread out of lists of the frames before: nothing was
/// sent for [`QUIET`]. (The title waits for both itself before it releases
/// anything at a frame reset; this does not take its word for it.) `None`: lists
/// kept coming.
fn at_rest<T>(work: impl FnOnce(&windows::Win32::Graphics::Direct3D12::ID3D12Device) -> T) -> Option<(T, Duration)> {
    const QUIET: Duration = Duration::from_millis(20);
    let began = Instant::now();
    let mut work = Some(work);
    for _ in 0..8 {
        let (sent, _) = crate::host::submissions();
        std::thread::sleep(QUIET);
        let done = crate::host::sendprep::at_rest(REST, |device| {
            // (Under the submission lock: it cannot move any more.)
            (crate::host::submissions().0 == sent).then(|| work.take().map(|work| work(device))).flatten()
        })?;
        if let Some(done) = done.0 {
            return Some((done, began.elapsed()));
        }
    }
    None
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
/// Frame resets the layer asks for of its own after one change, at most.
const AGAIN_MOST: u32 = 2;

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
            assert!(noted(false, false, 14 * MB, flags), "{flags:#x}");
            assert!(!noted(true, false, 14 * MB, flags), "its heap goes");
            assert!(!noted(false, true, 14 * MB, flags), "an upload may name it");
            assert!(!noted(false, false, MB - 1, flags), "too small");
        }
        assert!(!noted(false, false, 14 * MB, 0), "read only: streamed and sampled textures are not touched");
    }

    #[test]
    fn the_past_pool_stays_while_the_title_holds_an_object_of_it() {
        let gone = || Gone { heap_bytes: 939 * MB, texture_bytes: 980 * MB, layouts: vec![3], ..Default::default() };
        let mut g = gone();
        leave_pool(&mut g, 2, false);
        assert_eq!((g.heap_bytes, g.texture_bytes), (0, 980 * MB), "the released targets go all the same");
        let mut g = gone();
        leave_pool(&mut g, 2, true);
        assert_eq!(g.heap_bytes, 939 * MB);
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
        for texture in &old {
            released(texture, false, false, 28 * MB, 1);
        }
        assert!(ANY.load(Relaxed));
        let g = std::mem::take(&mut *gone());
        assert_eq!((g.textures.len(), g.texture_bytes), (20, 560 * MB));
        make_room(g, false);
        let empty = figures();
        assert!(empty.asked + 500 * MB <= full.asked, "{full:?} {empty:?}");
        assert!(WATCHED.load(Relaxed), "looked at for a while after");
        let new: Vec<ID3D12Resource> = (0..20).map(|_| target()).collect();
        let after = figures();
        assert!(after.used >= empty.used + 500 * MB && after.demoted[3] == 0, "{empty:?} {after:?}");
        // The queues are given work and come to its end as before.
        assert!(crate::host::sendprep::at_rest(S(5), |_| ()).is_some());
        drop((old, new));
        assert!(crate::host::sendprep::at_rest(S(5), |_| ()).is_some());
        // SAFETY: a plain query.
        unsafe { host.device.GetDeviceRemovedReason() }.unwrap();
    }
}
