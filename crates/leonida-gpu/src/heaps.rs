//! Host buffers cut from heaps of ours, for the buffers a frame makes and
//! lets go.
//!
//! A committed buffer is an allocation of the graphics kernel's on
//! Microsoft's runtime (`crate::made`): made and freed every frame by the
//! hundred, they keep the card at paging work. A placed buffer is a piece of
//! a heap that stays: making one maps nothing, and letting it go gives its
//! piece back for the next. vkd3d-proton cuts its buffers so by itself.
//!
//! A piece is whole multiples of 64 KiB, the alignment D3D12 places a
//! buffer on; it is given back when the host destroys the buffer, by a
//! private-data object of the buffer's that the host releases then (as
//! `crate::host`'s `Gone`). The layer lets a buffer go only once the
//! submissions that name it have finished (`crate::host::retire`, a list's
//! reset), so a piece is never taken again while the card may use it.
//!
//! What a piece holds when it is taken again is what the buffer before it
//! held: a committed buffer starts zeroed, a placed one does not. So only
//! buffers whose taker writes every byte it reads later are cut here: upload
//! memory the CPU fills, read-back buffers a copy fills, ray tracing's
//! structures, scratch, decoded inputs, instance arrays and compacted sizes
//! (zeroed by their maker), and a list's indirect arguments. Host copies of
//! title memory, which are read where nothing was written, stay committed
//! (the fed graphics heap's is placed over a heap of its own, new and
//! zeroed: `Host::uav_buffer_in_heap`).
//!
//! A piece may also be taken with no buffer in it ([`Tiles`]): the memory
//! that tiles of a reserved buffer are mapped to, ray tracing's structure
//! memory and positions' pool (`crate::sparse`), whose takers write every
//! byte before it is read too.
//!
//! **Heaps go back.** A piece is taken from the fullest heap that has room
//! for it, so that pieces gather in few heaps and the others empty. A heap
//! with every piece free is released, but for one spare of each kind kept
//! empty for the next buffers: made and let go every frame, they would
//! otherwise make and release a heap at the boundary, also while the card's
//! use is past the layer's target, where it stays on a small card. So
//! memory the reserved buffers give back is the card's again, but for one
//! heap. A heap's number stays its own while it lives (pieces name it); a released
//! one's number is taken by the next heap made. Releasing is safe once every
//! piece is free: a buffer's piece is given back when the host destroys the
//! buffer, and a [`Tiles`] only once no tile is mapped to it and no
//! submission may use it.
//!
//! **The card's heaps by use** (`LEONIDA_CARD_HEAP_KINDS`, on by default).
//! Without it every piece in the card's memory comes from one pool of heaps
//! of [`HEAP`]: the buffers a frame makes and lets go lie beside chunks that
//! stand for minutes (ray tracing's structures, streamed geometry), one
//! chunk of 64 KiB keeps 128 MiB, and the free space of the heaps stood at
//! 200 to 310 MB on an 8 GB card that was at its budget. With it
//! ([`route`]):
//!
//! - ray tracing's chunks ([`Tiles`] of its pool) and its buffers of
//!   prebuilt structures, 4 MiB each, take heaps of [`FIXED_HEAP`]
//!   ([`Kind::CardFixed`]), which go back as soon as their chunks do;
//! - streamed geometry's chunks take heaps of four of them on a small card,
//!   eight on others ([`Kind::CardGeometry`]);
//! - everything else keeps [`Kind::Card`], in heaps of [`SMALL_HEAP`] on a
//!   small card (the least that still holds [`MOST`]).
//!
//! What makes a piece safe to take again does not change: the same two ends
//! give it back (the host's destruction of its buffer, the drop of a
//! [`Tiles`]), each behind the fence of the submissions that used it, and a
//! heap still goes only once every piece of it is free. The heap a piece
//! comes from is all that moves, and the takers write every byte they read,
//! as above. Off, one pool and one size, as before.
//! Source: `docs/credits.md`.
//!
//! **The lock.** `POOLS` protects the table of heaps and their free pieces.
//! The driver call that makes a heap is made with no lock held; the heap is
//! installed under the lock afterwards, its number looked for again there
//! ([`take`]). A heap is released after the lock is let go ([`put_back`]).

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

use crate::cardmem::SpareTrim;

/// A heap's size, and the largest buffer cut from one (larger ones are
/// committed, as before).
const HEAP: u64 = 128 << 20;
const MOST: u64 = 32 << 20;

/// With `LEONIDA_CARD_HEAP_KINDS`: a heap of [`Kind::CardFixed`], a chunk of
/// streamed geometry (`crate::pieces`) and a heap of [`Kind::Card`] on a
/// small card (`crate::cardmem::small_host_card`).
pub(crate) const FIXED_HEAP: u64 = 4 << 20;
const GEOMETRY_CHUNK: u64 = crate::pieces::CHUNK;
const SMALL_HEAP: u64 = 32 << 20;

/// The bytes of a heap of `kind`, by the switch and whether the card is
/// small.
fn heap_size_for(kind: Kind, by_use: bool, small: impl FnOnce() -> bool) -> u64 {
    if !by_use {
        return HEAP;
    }
    match kind {
        Kind::CardFixed => FIXED_HEAP,
        Kind::CardGeometry => GEOMETRY_CHUNK * if small() { 4 } else { 8 },
        Kind::Card if small() => SMALL_HEAP,
        Kind::Card | Kind::Upload | Kind::ReadBack | Kind::Shared => HEAP,
    }
}

/// [`heap_size_for`] on this run and card.
fn heap_size(kind: Kind) -> u64 {
    heap_size_for(kind, crate::perf_flags::card_heap_kinds(), crate::cardmem::small_host_card)
}

/// The kind a piece of `len` bytes asked of `kind` for `pool` with no buffer
/// in it comes from (`by_use`: `LEONIDA_CARD_HEAP_KINDS`).
fn route(kind: Kind, pool: crate::hostmem::Pool, len: u64, by_use: bool) -> Kind {
    use crate::hostmem::Pool;
    match (kind, pool) {
        (Kind::Card, Pool::RayTracing) if by_use && len <= FIXED_HEAP => Kind::CardFixed,
        (Kind::Card, Pool::Geometry) if by_use && len == GEOMETRY_CHUNK => Kind::CardGeometry,
        (kind, _) => kind,
    }
}

/// Where a buffer of prebuilt ray-tracing structures of `size` bytes goes:
/// with `LEONIDA_CARD_HEAP_KINDS`, one of exactly [`FIXED_HEAP`] takes a
/// heap of that size, and one made for a single large structure is
/// committed (`None`: it stands as long as the world around it, and would
/// keep a shared heap). Else [`Kind::Card`].
///
/// `shared`: a buffer several structures share (`crate::rt`'s slab, not one
/// made for a single large structure). With `LEONIDA_RT_SLAB_2M` such a
/// buffer is 2 MiB, and it takes a piece of a heap of [`FIXED_HEAP`] too (two
/// to a heap) rather than being committed.
pub(crate) fn structures_kind(size: u64, shared: bool) -> Option<Kind> {
    structures_kind_for(size, shared, crate::perf_flags::card_heap_kinds())
}

fn structures_kind_for(size: u64, shared: bool, by_use: bool) -> Option<Kind> {
    match size {
        _ if !by_use => Some(Kind::Card),
        FIXED_HEAP => Some(Kind::CardFixed),
        _ if shared && size < FIXED_HEAP && size % STEP == 0 => Some(Kind::CardFixed),
        _ => None,
    }
}

/// The piece a buffer of `size` bytes takes (whole 64 KiB steps); `None`
/// where it is larger than [`MOST`] (the caller commits it).
fn piece_len(size: u64) -> Option<u64> {
    let len = size.max(1).next_multiple_of(STEP);
    (len <= MOST).then_some(len)
}
/// What a buffer is placed on (`D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT`).
const STEP: u64 = 64 << 10;

/// Where a buffer's memory is and how it is reached.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum Kind {
    /// The card's memory; shaders may write it.
    Card = 0,
    /// Upload memory, mapped for writing.
    Upload = 1,
    /// Read-back memory.
    ReadBack = 2,
    /// System memory the CPU maps (write-back) and shaders read and write
    /// (`Host::shared_buffer`'s).
    Shared = 3,
    /// The card's memory, for ray tracing's chunks and buffers of prebuilt
    /// structures (`LEONIDA_CARD_HEAP_KINDS`).
    CardFixed = 4,
    /// The card's memory, for streamed geometry's chunks (the same).
    CardGeometry = 5,
}

/// How many [`Kind`]s there are.
const KINDS: usize = 6;

/// Whether the kind of this number lies in the card's memory.
fn on_card(kind: usize) -> bool {
    kind == Kind::Card as usize || kind == Kind::CardFixed as usize || kind == Kind::CardGeometry as usize
}

impl Kind {
    /// Where its heaps lie, for `crate::hostmem`.
    fn place(self) -> crate::hostmem::Place {
        if on_card(self as usize) { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc }
    }
}

struct Heap {
    heap: ID3D12Heap,
    /// Its bytes ([`heap_size`]).
    size: u64,
    free: Free,
    /// When it was last left with every piece free (`crate::host::now_ms`);
    /// `None` while a piece of it is taken. For the spare's release under
    /// pressure ([`second`]).
    empty_since: Option<u64>,
}

impl Heap {
    fn empty(&self) -> bool {
        self.free.empty(self.size)
    }
}

/// A heap's free pieces, apart from the heap (no device needed to test them).
struct Free {
    /// Offset to length, none touching another.
    pieces: BTreeMap<u64, u64>,
    /// Their bytes.
    bytes: u64,
}

impl Free {
    /// A new heap of `size` bytes whose first piece, `len` bytes at 0, is taken.
    fn first_taken(size: u64, len: u64) -> Free {
        let mut pieces = BTreeMap::new();
        if size > len {
            pieces.insert(len, size - len);
        }
        Free {
            pieces,
            bytes: size - len,
        }
    }

    /// The first free piece at least `len` long: its offset and length.
    fn fit(&self, len: u64) -> Option<(u64, u64)> {
        self.pieces
            .iter()
            .find(|&(_, &n)| n >= len)
            .map(|(&at, &n)| (at, n))
    }

    /// `len` bytes taken from the front of the free piece of `n` at `at` ([`Free::fit`]'s).
    fn take(&mut self, at: u64, n: u64, len: u64) {
        self.pieces.remove(&at);
        if n > len {
            self.pieces.insert(at + len, n - len);
        }
        self.bytes -= len;
    }

    /// A piece free again: joined with the free pieces beside it.
    fn give_back(&mut self, mut at: u64, mut len: u64) {
        self.bytes += len;
        if let Some((&before, &n)) = self.pieces.range(..at).next_back()
            && before + n == at
        {
            self.pieces.remove(&before);
            at = before;
            len += n;
        }
        if let Some(&n) = self.pieces.get(&(at + len)) {
            self.pieces.remove(&(at + len));
            len += n;
        }
        self.pieces.insert(at, len);
    }

    /// Every piece of a heap of `size` bytes is free.
    fn empty(&self, size: u64) -> bool {
        self.bytes == size
    }
}

#[derive(Default)]
struct Pool {
    /// By number; `None`: released, the number free for the next heap made.
    heaps: Vec<Option<Heap>>,
    /// Whether a heap of this kind may be made now ([`Growth`]).
    growth: Growth,
}
// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Pool {}

/// Whether a pool may make a heap. A creation refused for want of memory
/// (`E_OUTOFMEMORY`: the card or the system was full a moment) is tried again
/// a second later ([`RETRY_MS`]), its buffers committed meanwhile, and after
/// each refusal in a row twice as late, up to [`RETRY_MOST_MS`]; refused
/// otherwise (the device is lost, the kind is not supported), or with
/// `LEONIDA_HEAP_RETRY=0`, no heap of the kind is made again, as before 2.0.5.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Growth {
    #[default]
    Ready,
    /// Refused for want of memory `streak` times in a row (from 1): not
    /// tried again before `at` (`crate::host::now_ms`).
    RetryAfter { at: u64, streak: u32 },
    /// Refused for good.
    Unsupported,
}

/// How long a pool waits after a creation refused for want of memory, and
/// the longest it waits after refusals in a row.
const RETRY_MS: u64 = 1_000;
const RETRY_MOST_MS: u64 = 30_000;

/// The wait after the `streak`th refusal in a row (from 1): 1 s, 2 s, 4 s...
/// up to [`RETRY_MOST_MS`].
fn retry_delay(streak: u32) -> u64 {
    RETRY_MS.checked_shl(streak.saturating_sub(1)).unwrap_or(u64::MAX).min(RETRY_MOST_MS)
}

impl Growth {
    fn allowed(self, now: u64) -> bool {
        match self {
            Self::Ready => true,
            Self::RetryAfter { at, .. } => now >= at,
            Self::Unsupported => false,
        }
    }

    /// The state after a creation refused with `error` at `now`; `retry`:
    /// whether a refusal for want of memory is tried again
    /// (`LEONIDA_HEAP_RETRY`).
    fn failed(self, error: Option<HRESULT>, now: u64, retry: bool) -> Self {
        if retry && self != Self::Unsupported && error == Some(HRESULT(crate::object::E_OUTOFMEMORY)) {
            let streak = match self {
                Self::RetryAfter { streak, .. } => streak.saturating_add(1),
                _ => 1,
            };
            Self::RetryAfter { at: now.saturating_add(retry_delay(streak)), streak }
        } else {
            Self::Unsupported
        }
    }
}

static POOLS: Mutex<[Pool; KINDS]> = Mutex::new([const { Pool { heaps: Vec::new(), growth: Growth::Ready } }; KINDS]);

/// Heaps made again after a creation refused for want of memory, creations
/// tried again and refused again, and first refusals (a pool that was
/// ready): since the start.
static RETRIED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A heap's name for the debug layer and DRED: its kind, a number no other
/// heap had (a released heap's slot is taken by the next one, and DRED can
/// list released heaps beside live ones) and its size. Adapted from
/// skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
fn heap_name(kind: Kind, size: u64) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let generation = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("placed buffer heap {kind:?} gen={generation} bytes={size}")
}

/// Buffers placed, buffers given back, pieces lost (a buffer that took no
/// private data), heaps released.
static COUNT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

fn pools() -> std::sync::MutexGuard<'static, [Pool; KINDS]> {
    POOLS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A piece of `len` bytes of a heap of `kind`: the heap, its number and the
/// offset. Taken from the fullest heap with a free piece that long (module
/// comment, "Heaps go back"), first fit within it; a heap is made when none
/// has room.
///
/// `POOLS` protects the table only: the heap is made with no lock held, so
/// that a creation (a driver call of 128 MiB) never holds up the buffers the
/// host gives back ([`put_back`]) or another take that finds room. The made
/// heap is then installed under the lock, in a free number looked for again
/// (one may have been released meanwhile), with its first piece cut from it.
/// A heap is in `POOLS` only once installed, so nothing cuts from it or
/// releases it before. Two takes short of room at once make a heap each; one
/// that empties goes by the rule for empty heaps, as any other.
#[track_caller]
fn take(device: &ID3D12Device, kind: Kind, len: u64) -> Option<(ID3D12Heap, usize, u64)> {
    {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        let fullest = pool
            .heaps
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let h = h.as_ref().filter(|h| h.free.bytes >= len)?;
                let (at, n) = h.free.fit(len)?;
                Some((h.free.bytes, i, at, n))
            })
            .min_by_key(|&(free, ..)| free);
        if let Some((_, i, at, n)) = fullest
            && let Some(h) = pool.heaps[i].as_mut()
        {
            let was_empty = h.empty();
            h.free.take(at, n, len);
            h.empty_since = None;
            let found = (h.heap.clone(), i, at);
            if kind == Kind::Upload {
                keep_note_reuse(was_empty);
                keep_note_kept(&pool.heaps);
            }
            return Some(found);
        }
        if !pool.growth.allowed(crate::host::now_ms()) {
            return None;
        }
    }
    let size = heap_size(kind);
    let started = (kind == Kind::Upload && crate::phasestats::on()).then(std::time::Instant::now);
    let heap = make(device, kind, false);
    if let Some(started) = started {
        keep_note_creation(started.elapsed(), heap.is_some());
    }
    let heap = heap?;
    let made = Heap {
        heap: heap.clone(),
        size,
        free: Free::first_taken(size, len),
        empty_since: None,
    };
    let mut pools = pools();
    let pool = &mut pools[kind as usize];
    if matches!(pool.growth, Growth::RetryAfter { .. }) {
        pool.growth = Growth::Ready;
        let n = RETRIED[0].fetch_add(1, Ordering::Relaxed) + 1;
        if crate::perf_flags::worth_saying(n) {
            tracing::info!(?kind, made_again = n, "a heap for placed buffers made again after a refusal: buffers of this kind are placed again");
        }
    }
    let number = match pool.heaps.iter().position(Option::is_none) {
        Some(i) => {
            pool.heaps[i] = Some(made);
            i
        }
        None => {
            pool.heaps.push(Some(made));
            pool.heaps.len() - 1
        }
    };
    Some((heap, number, 0))
}

/// A heap of `kind`, made, counted, its residency and name set; `None`
/// when the driver refuses it (the pool's [`Growth`] says what follows).
/// `ahead`: made ahead ([`ahead`]), with no take waiting for it: a refusal
/// is counted and leaves the pool's [`Growth`] as it is, which only a real
/// take decides (the next take short of room tries, and is refused or not
/// by itself). `#[track_caller]`: `crate::made::at` names the taker.
#[track_caller]
fn make(device: &ID3D12Device, kind: Kind, ahead: bool) -> Option<ID3D12Heap> {
    let size = heap_size(kind);
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: size,
        Properties: match kind {
            Kind::Card | Kind::CardFixed | Kind::CardGeometry => {
                D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }
            }
            Kind::Upload => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() },
            Kind::ReadBack => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
            Kind::Shared => D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                ..Default::default()
            },
        },
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation.
    let made = unsafe { device.CreateHeap(&desc, &mut heap) };
    let error = made.as_ref().err().map(windows::core::Error::code);
    let Some(heap) = made.ok().and(heap) else {
        if ahead {
            let n = AHEAD_REFUSED.fetch_add(1, Ordering::Relaxed) + 1;
            if crate::perf_flags::worth_saying(n) {
                tracing::info!(
                    ?kind,
                    ?error,
                    refused_ahead = n,
                    "placed buffers: a heap made ahead was refused; the next take short of room tries by itself \
                     (LEONIDA_HEAP_AHEAD)"
                );
            }
            return None;
        }
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        let previous = pool.growth;
        pool.growth = previous.failed(error, crate::host::now_ms(), crate::perf_flags::heap_retry());
        let state = pool.growth;
        drop(pools);
        match (previous, state) {
            (Growth::Ready, Growth::RetryAfter { .. }) => {
                let n = RETRIED[2].fetch_add(1, Ordering::Relaxed) + 1;
                if crate::perf_flags::worth_saying(n) {
                    tracing::warn!(
                        ?kind,
                        ?error,
                        refused = n,
                        "no heap for placed buffers: buffers of this kind are committed, a heap is tried again in a \
                         second (LEONIDA_HEAP_RETRY)"
                    );
                }
            }
            (Growth::RetryAfter { .. }, Growth::RetryAfter { streak, .. }) => {
                let n = RETRIED[1].fetch_add(1, Ordering::Relaxed) + 1;
                if crate::perf_flags::worth_saying(n) {
                    tracing::info!(
                        ?kind,
                        ?error,
                        refused_again = n,
                        in_a_row = streak,
                        wait_ms = retry_delay(streak),
                        "no heap for placed buffers yet: tried again later"
                    );
                }
            }
            (previous, Growth::Unsupported) if previous != Growth::Unsupported => tracing::warn!(
                ?kind,
                ?error,
                "no heap for placed buffers: buffers of this kind are committed from now on"
            ),
            _ => {}
        }
        return None;
    };
    crate::made::at("heap of placed buffers", size);
    crate::hostmem::heap_of_pieces(kind.place(), size);
    crate::residency::set_heap(
        device,
        &heap,
        if on_card(kind as usize) { crate::residency::Priority::Critical } else { crate::residency::Priority::Low },
    );
    crate::host::name(&heap, || heap_name(kind, size));
    Some(heap)
}

// Heaps made ahead (`LEONIDA_HEAP_AHEAD`, off by default).
//
// A take short of room makes its heap on the taker's thread: a driver call
// of 128 MiB that commits and clears the memory, tens of ms in which the
// taker (the streaming threads, for the textures' upload memory) waits. On a
// 5090 at 4K, 19 of 38 frames over 88 ms had streaming threads in it, two or
// three at once (`LEONIDA_HITCH_MS` stacks). With the switch on, a take that
// leaves an upload pool with less than a quarter of a heap free in all
// ([`AHEAD_BELOW`]) has one made on a thread of its own, one at a time; the
// next take short of room finds it. It is the pool's one spare (module
// comment, "Heaps go back"): no more memory than the pool keeps once its
// buffers go back, held a little sooner.
//
// Not made while the pool still has room (a quarter of a heap or more free):
// a pool that fills only now and then does not keep a second heap for good.
// Not made while the RAM is short ([`ram_short_now`]): that is when
// `LEONIDA_HEAP_SPARE_TRIM` lets the upload spare go, and a heap made ahead
// then would be let go again a second later. A heap refused here leaves the
// pool's [`Growth`] as it was ([`make`]): only a take decides it.

/// Whether a heap of each kind is being made ahead.
static AHEAD: [std::sync::atomic::AtomicBool; 4] = [const { std::sync::atomic::AtomicBool::new(false) }; 4];
/// Heaps made ahead and put in their pool since the start (one let go at
/// once, the pool having another empty heap by then, is not counted).
static AHEAD_MADE: AtomicU64 = AtomicU64::new(0);
/// Heaps made ahead that the driver refused, since the start.
static AHEAD_REFUSED: AtomicU64 = AtomicU64::new(0);
/// A heap is made ahead once a pool has less than this free in all.
const AHEAD_BELOW: u64 = HEAP / 4;

/// `LEONIDA_HEAP_AHEAD`: read once.
fn ahead_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_HEAP_AHEAD");
        if on {
            tracing::info!("placed buffers: an upload pool left without an empty heap has one made ahead on a thread of its own (LEONIDA_HEAP_AHEAD)");
        }
        on
    })
}

/// Which kinds are made ahead: the upload memory the streaming threads take.
fn ahead_kind(kind: Kind) -> bool {
    kind == Kind::Upload
}

/// Whether a pool with `free` bytes free in all heaps, making heaps
/// `growth`, has a heap made ahead, the RAM `ram_short` (asked only then).
fn ahead_wanted(growth: Growth, free: u64, ram_short: impl FnOnce() -> bool) -> bool {
    growth == Growth::Ready && free < AHEAD_BELOW && !ram_short()
}

/// After a take of `kind`: a heap made ahead when the pool has less than
/// [`AHEAD_BELOW`] free, may grow, the RAM is not short and none is being
/// made.
fn ahead(device: &ID3D12Device, kind: Kind) {
    if !ahead_kind(kind) || !ahead_on() || AHEAD[kind as usize].load(Ordering::Acquire) {
        return;
    }
    let (growth, free) = {
        let pools = pools();
        let pool = &pools[kind as usize];
        (pool.growth, pool.heaps.iter().flatten().map(|h| h.free.bytes).sum::<u64>())
    };
    if !ahead_wanted(growth, free, ram_short_now) {
        return;
    }
    if AHEAD[kind as usize].swap(true, Ordering::AcqRel) {
        return;
    }
    let device = device.clone();
    let made = std::thread::Builder::new().name("leonida-heap-ahead".into()).spawn(move || {
        let started = crate::phasestats::on().then(std::time::Instant::now);
        let heap = make(&device, kind, true);
        if let Some(started) = started {
            keep_note_creation(started.elapsed(), heap.is_some());
        }
        if let Some(heap) = heap {
            install_empty(kind, heap);
        }
        AHEAD[kind as usize].store(false, Ordering::Release);
    });
    if made.is_err() {
        AHEAD[kind as usize].store(false, Ordering::Release);
    }
}

/// A heap made ahead, put in its pool with every piece free: the pool's
/// spare. Released at once if the pool found another empty one meanwhile.
fn install_empty(kind: Kind, heap: ID3D12Heap) {
    let size = heap_size(kind);
    let spare = Heap { heap, size, free: Free::first_taken(size, 0), empty_since: Some(crate::host::now_ms()) };
    let extra = {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        if pool.heaps.iter().flatten().any(Heap::empty) {
            Some(spare)
        } else {
            match pool.heaps.iter().position(Option::is_none) {
                Some(i) => pool.heaps[i] = Some(spare),
                None => pool.heaps.push(Some(spare)),
            }
            None
        }
    };
    if extra.is_none() {
        let n = AHEAD_MADE.fetch_add(1, Ordering::Relaxed) + 1;
        if crate::perf_flags::worth_saying(n) {
            tracing::info!(?kind, made_ahead = n, "placed buffers: a heap made ahead (LEONIDA_HEAP_AHEAD)");
        }
    }
    release(kind as usize, extra);
}

/// Gives a placed buffer's piece back ([`put_back`]), counted.
fn give(kind: usize, heap: usize, at: u64, len: u64) {
    put_back(kind, heap, at, len);
    COUNT[1].fetch_add(1, Ordering::Relaxed);
}

/// A piece free again: joined with the free pieces beside it. A heap it
/// leaves empty is released unless it is its kind's spare (module comment,
/// "Heaps go back").
fn put_back(kind: usize, heap: usize, at: u64, len: u64) {
    let released = {
        let mut pools = pools();
        let pool = &mut pools[kind];
        let Some(Some(h)) = pool.heaps.get_mut(heap) else { return };
        h.free.give_back(at, len);
        if h.empty() {
            h.empty_since = Some(crate::host::now_ms());
        }
        let emptied = pool.heaps[heap].as_ref().is_some_and(Heap::empty);
        let others = pool
            .heaps
            .iter()
            .enumerate()
            .filter_map(|(i, h)| (i != heap && h.as_ref().is_some_and(Heap::empty)).then_some(i));
        let keep = kind == Kind::Upload as usize && keep_on();
        let retire = retire_after_put_back(keep, KEEP_SPARES.load(Ordering::Relaxed), heap, emptied, others);
        let released = retire.and_then(|i| pool.heaps[i].take());
        if kind == Kind::Upload as usize {
            keep_note_kept(&pool.heaps);
        }
        released
    };
    // Dropped outside the lock: the host's release of the heap.
    release(kind, released);
}

/// A heap taken out of its pool goes back to the system: counted, with the
/// pool lock let go (the host's release of the heap may enter the driver).
fn release(kind: usize, released: Option<Heap>) {
    if let Some(h) = released {
        let place = if on_card(kind) { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc };
        crate::hostmem::heap_of_pieces_gone(place, h.size);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        // Here, or on a thread of its own (`LEONIDA_HEAP_DEFER_RELEASE`).
        crate::heapreap::release(h.heap, h.size);
    }
}

// Several empty upload heaps kept (`LEONIDA_HEAP_KEEP_EMPTY`, off by default).
//
// A pool keeps one empty heap of 128 MiB for the next buffers ([`put_back`]);
// the streaming threads' upload memory takes and gives back heaps faster
// than that, and a heap made on the submission thread is a driver call that
// commits and clears 128 MiB, tens of ms of the frame. With the switch on, an
// upload heap that empties is kept while fewer than [`KEEP_MAX`] others are
// empty ([`retire_on_return`]): eight heaps, 1 GiB of the PC's memory, never
// more. The limit ([`keep_spares`], set once a second) follows the pressure:
// 0 while the card's use is past three quarters of its budget (the empty
// heaps all go back and none is kept), 0 or 1 while the RAM is short (1 while
// the commit and physical memory left are both over 1 GiB, 0 under it), else
// [`KEEP_MAX`]. Once a second ([`keep_second`]) one empty heap that has stayed
// empty [`KEEP_IDLE_MS`] goes back ([`trim_upload`]); under pressure every one
// over the limit does. What a kept heap holds is nothing (every piece
// free), so nothing drawn changes. With the switch off, none of this runs.
//
// With `LEONIDA_PHASE_STATS=1` the pool's heaps are counted whatever the
// switch ([`keep_report`]): to compare a run with and without.

/// The empty upload heaps kept at most.
const KEEP_MAX: usize = 8;
/// An empty heap goes back after this long empty.
const KEEP_IDLE_MS: u64 = 10_000;
/// The empty heaps kept now allowed (set once a second, [`keep_second`]).
static KEEP_SPARES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(KEEP_MAX);

/// `LEONIDA_HEAP_KEEP_EMPTY`: read once.
fn keep_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_HEAP_KEEP_EMPTY");
        if on {
            tracing::info!(
                limit = KEEP_MAX,
                "placed buffers: up to several empty upload heaps are kept, fewer under pressure (LEONIDA_HEAP_KEEP_EMPTY)"
            );
        }
        on
    })
}

/// The RAM's last answer for the upload spares and the arenas made ahead
/// (`crate::texevents`), one sample for both ([`ram_sample`]).
static RAM_LOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the RAM was short at the last sample (a load: callers hold locks).
pub(crate) fn ram_low() -> bool {
    RAM_LOW.load(Ordering::Relaxed)
}

/// Samples the RAM: whether it is short ([`ram_short`], two lines) and the
/// bytes left to commit and physically free.
fn ram_sample() -> (bool, Option<(u64, u64)>) {
    let left = ram_left();
    let low = ram_short(RAM_LOW.load(Ordering::Relaxed), left);
    RAM_LOW.store(low, Ordering::Relaxed);
    (low, left)
}

/// The empty upload heaps kept under the pressure: 0 where the card's use
/// (`video`, the host's four figures with the budget and the use last) is
/// past three quarters of its budget; [`KEEP_MAX`] where the RAM is not
/// short; else 1 while the commit and physical memory left are both at least
/// 1 GiB and 0 under it. A sample that failed does not relax a limit: it
/// stays at most 1.
fn keep_spares(ram_short: bool, left: Option<(u64, u64)>, video: Option<[u64; 4]>, previous: usize) -> usize {
    if video.is_some_and(|[_, _, budget, used]| budget > 0 && used > budget / 4 * 3) {
        return 0;
    }
    if !ram_short {
        return KEEP_MAX;
    }
    left.map_or(previous.min(1), |(commit, physical)| usize::from(commit.min(physical) >= 1 << 30))
}

/// Whether an empty heap goes back at `now` in the once-a-second trim:
/// `empty` heaps are empty, this one since `since`, `limit` allowed, and
/// `newest`: it is the one emptied last.
fn trim_upload(empty: usize, since: Option<u64>, now: u64, limit: usize, newest: bool) -> bool {
    match limit {
        0 => true,
        1 => !newest || since.is_none_or(|t| now.saturating_sub(t) >= KEEP_IDLE_MS),
        _ => empty > 2 && since.is_some_and(|t| now.saturating_sub(t) >= KEEP_IDLE_MS),
    }
}

/// The heap to let go when `returned` (a heap number) has just emptied and
/// `others` are the numbers of the other empty heaps, with `limit` allowed:
/// at 0 the returned one; at 1 another (the newest stays); else the returned
/// one once `limit` others are empty already.
fn retire_on_return(limit: usize, returned: usize, mut others: impl Iterator<Item = usize>) -> Option<usize> {
    match limit {
        0 => Some(returned),
        1 => others.next(),
        _ => others.nth(limit - 1).map(|_| returned),
    }
}

/// What [`put_back`] lets go when `heap` has just emptied (`emptied`, and of
/// the upload kind): with the switch off ([`keep_on`]) the rule before, one
/// empty heap kept; with it on, [`retire_on_return`].
fn retire_after_put_back(keep: bool, limit: usize, heap: usize, emptied: bool, mut others: impl Iterator<Item = usize>) -> Option<usize> {
    if !emptied {
        None
    } else if keep {
        retire_on_return(limit, heap, others)
    } else {
        others.next().map(|_| heap)
    }
}

/// Once a second, with the RAM sampled (`sample`, [`ram_sample`]): sets the
/// limit by the pressure and lets go the empty upload heaps it says
/// ([`trim_upload`]): one a second without pressure, all over the limit
/// with it. Nothing with the switch off.
fn keep_second(sample: Option<(bool, Option<(u64, u64)>)>) {
    let Some((low, left)) = sample.filter(|_| keep_on()) else { return };
    let video = crate::host::host().and_then(|h| h.video_memory());
    let limit = keep_spares(low, left, video, KEEP_SPARES.load(Ordering::Relaxed));
    KEEP_SPARES.store(limit, Ordering::Relaxed);
    let pressure = limit < KEEP_MAX;
    let now = crate::host::now_ms();
    let mut retired = Vec::new();
    {
        let mut pools = pools();
        let pool = &mut pools[Kind::Upload as usize];
        let empties = pool.heaps.iter().enumerate().filter_map(|(i, h)| h.as_ref().filter(|h| h.empty()).map(|h| (i, h.empty_since)));
        let empty = empties.clone().count();
        let newest = empties.max_by_key(|&(_, since)| since).map(|(i, _)| i);
        for (i, slot) in pool.heaps.iter_mut().enumerate() {
            if slot.as_ref().is_some_and(|h| h.empty() && trim_upload(empty, h.empty_since, now, limit, newest == Some(i)))
                && let Some(h) = slot.take()
            {
                retired.push(h);
                if !pressure {
                    break;
                }
            }
        }
        keep_note_kept(&pool.heaps);
    }
    for h in retired {
        KEEP_COUNT[KEEP_TRIMMED].fetch_add(1, Ordering::Relaxed);
        release(Kind::Upload as usize, Some(h));
    }
}

/// With `LEONIDA_PHASE_STATS=1`, the upload heaps since the last line: made
/// (and the time it took, in all and on the submission thread, where the
/// frame waits for it), taken again from the empty ones, and let go by the
/// once-a-second trim; and the bytes of empty heaps held now and at most.
const KEEP_MADE: usize = 0;
const KEEP_REUSED: usize = 1;
const KEEP_TRIMMED: usize = 2;
const KEEP_REFUSED: usize = 3;
static KEEP_COUNT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Nanoseconds spent making upload heaps: in all, on the submission thread.
static KEEP_NS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Bytes of empty upload heaps now, and at most since the last line.
static KEEP_KEPT: AtomicU64 = AtomicU64::new(0);
static KEEP_PEAK: AtomicU64 = AtomicU64::new(0);

/// A heap of the upload pool was made (`made`) in `took`; counted with the
/// stats on.
fn keep_note_creation(took: std::time::Duration, made: bool) {
    if !made {
        KEEP_COUNT[KEEP_REFUSED].fetch_add(1, Ordering::Relaxed);
        return;
    }
    let ns = took.as_nanos().min(u128::from(u64::MAX)) as u64;
    KEEP_COUNT[KEEP_MADE].fetch_add(1, Ordering::Relaxed);
    KEEP_NS[0].fetch_add(ns, Ordering::Relaxed);
    if crate::texevents::in_submission() {
        KEEP_NS[1].fetch_add(ns, Ordering::Relaxed);
    }
}

/// A take of the upload pool found a heap (`was_empty`: with no piece taken).
fn keep_note_reuse(was_empty: bool) {
    if was_empty && crate::phasestats::on() {
        KEEP_COUNT[KEEP_REUSED].fetch_add(1, Ordering::Relaxed);
    }
}

/// The bytes of empty heaps among `heaps` (the upload pool's), counted with
/// the stats on, under the pool lock.
fn keep_note_kept(heaps: &[Option<Heap>]) {
    if !crate::phasestats::on() {
        return;
    }
    let kept: u64 = heaps.iter().flatten().filter(|h| h.empty()).map(|h| h.size).sum();
    KEEP_KEPT.store(kept, Ordering::Relaxed);
    KEEP_PEAK.fetch_max(kept, Ordering::Relaxed);
}

/// With the frame line of `LEONIDA_PHASE_STATS=1`: the upload heaps' line
/// ([`KEEP_COUNT`]).
pub(crate) fn keep_report(frames: u64) {
    if !crate::phasestats::on() {
        return;
    }
    let take = |a: &AtomicU64| a.swap(0, Ordering::Relaxed);
    let (made, reused, trimmed, refused) = (
        take(&KEEP_COUNT[KEEP_MADE]),
        take(&KEEP_COUNT[KEEP_REUSED]),
        take(&KEEP_COUNT[KEEP_TRIMMED]),
        take(&KEEP_COUNT[KEEP_REFUSED]),
    );
    let (all_ns, submit_ns) = (take(&KEEP_NS[0]), take(&KEEP_NS[1]));
    let kept = KEEP_KEPT.load(Ordering::Relaxed);
    let peak = KEEP_PEAK.swap(kept, Ordering::Relaxed).max(kept);
    tracing::info!(
        "upload heaps (LEONIDA_HEAP_KEEP_EMPTY {}), over {frames} frames: {made} made during the game ({:.1} ms in all,          {:.1} ms on the submission thread), {refused} refused, {reused} taken again from the empty ones, {trimmed} let go by          the trim; empty heaps held {} MiB now, {} MiB at most (limit {} heaps)",
        if keep_on() { "on" } else { "off" },
        all_ns as f64 / 1e6,
        submit_ns as f64 / 1e6,
        kept >> 20,
        peak >> 20,
        KEEP_SPARES.load(Ordering::Relaxed),
    );
}

// The spares under pressure (`LEONIDA_HEAP_SPARE_TRIM`,
// `crate::cardmem::heap_defaults`): unset, the card's only, on cards of 2 to
// 8.5 GiB; `1`, the PC memory's too, on any card; `0`, none.
//
// Each kind keeps one empty heap of 128 MB for the next buffers ([`put_back`]),
// for the whole run. Under pressure that heap is memory nothing uses: the
// card's spare while the card's use is past its target (128 MB of the card),
// the upload, read-back and shared spares while Windows is short of RAM (up
// to 384 MB of the PC's memory). Once a second ([`second`]) a spare that has
// stayed empty long enough goes back:
//
// - the card's, after [`CARD_OVER_IDLE_MS`] while the use is past the
//   budget, after [`CARD_NEAR_IDLE_MS`] while it is past the target;
// - the others, after [`RAM_IDLE_MS`] while the RAM is short: less than
//   [`RAM_SHORT`] left to commit or physically free, until both are back
//   above [`RAM_BACK`] (two lines, so a figure at one does not flicker).
//   Only with the variable set to `1`: no run has exercised it, and on a PC
//   of 16 GB, short of RAM for a whole game, it could release and make a heap
//   of 128 MB again and again.
//
// A pool that may not make a heap now (a creation refused a moment ago,
// [`Growth`]) keeps its spare: its next buffer could not have another. What
// a spare held is nothing (every piece free), so nothing drawn changes; the
// next buffers that need room make a heap again, at most one a second per
// kind while the pressure lasts.
// Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.

const CARD_OVER_IDLE_MS: u64 = 1_000;
const CARD_NEAR_IDLE_MS: u64 = 5_000;
const RAM_IDLE_MS: u64 = 1_000;
const RAM_SHORT: u64 = 2 << 30;
const RAM_BACK: u64 = 3 << 30;

/// `LEONIDA_HEAP_SPARE_TRIM`: which spares go back under pressure (comment
/// above), read once (`crate::cardmem::heap_defaults`) and said in the log.
fn spare_trim() -> SpareTrim {
    static TRIM: std::sync::OnceLock<SpareTrim> = std::sync::OnceLock::new();
    *TRIM.get_or_init(|| {
        let trim = crate::cardmem::heap_defaults().spare_trim;
        match trim {
            SpareTrim::Off => {}
            SpareTrim::Card => tracing::info!(
                "placed buffers: the card's empty spare heap goes back while the card is past its target; the PC \
                 memory's stay (LEONIDA_HEAP_SPARE_TRIM=1 gives them back too while the RAM is short)"
            ),
            SpareTrim::All => tracing::info!(
                "placed buffers: an empty spare heap goes back while the card is past its target (its own) or the \
                 RAM is short (the others) (LEONIDA_HEAP_SPARE_TRIM)"
            ),
        }
        trim
    })
}

/// How long an empty heap of `kind` must have stayed so to go back: `card`
/// as [`card_idle_ms`] says; `short`: the RAM is ([`ram_short`]), asked only
/// with [`SpareTrim::All`]. None: it stays.
fn spare_idle_ms(kind: usize, card: Option<u64>, short: bool) -> Option<u64> {
    if on_card(kind) { card } else { short.then_some(RAM_IDLE_MS) }
}

/// Whether the RAM is short, with the last answer `before` and the bytes
/// left to commit and physically free (none: the query failed, the answer
/// stays).
fn ram_short(before: bool, left: Option<(u64, u64)>) -> bool {
    let Some((commit, physical)) = left else { return before };
    commit.min(physical) < if before { RAM_BACK } else { RAM_SHORT }
}

/// How long the card's spare must have stayed empty to go back, by the
/// card's figures: none while the use is below its target.
fn card_idle_ms(f: Option<crate::cardmem::Figures>) -> Option<u64> {
    let f = f?;
    if f.over_budget() {
        Some(CARD_OVER_IDLE_MS)
    } else if f.budget != 0 && f.used >= f.target() {
        Some(CARD_NEAR_IDLE_MS)
    } else {
        None
    }
}

/// Whether an empty heap `empty_since` that long goes back at `now` after
/// `idle_ms`, its pool's making of heaps `growth`.
fn spare_goes(growth: Growth, empty_since: Option<u64>, now: u64, idle_ms: u64) -> bool {
    growth.allowed(now) && empty_since.is_some_and(|since| now.saturating_sub(since) >= idle_ms)
}

/// Bytes left to commit and physically free, from Windows.
fn ram_left() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: plain data the call fills in.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: a sized structure.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some((m.ullAvailPageFile, m.ullAvailPhys))
}

/// Whether the RAM is short now, for a heap emptied with
/// `LEONIDA_HEAP_DEFER_RELEASE` (`crate::heapreap`): asked of Windows at
/// the call (a heap empties a few times a second at most), with the line
/// [`second`] last kept (`LEONIDA_HEAP_SPARE_TRIM`; [`RAM_SHORT`] when it
/// keeps none).
pub(crate) fn ram_short_now() -> bool {
    ram_short(RAM_SHORT_NOW.load(Ordering::Relaxed), ram_left())
}

/// The RAM's last answer ([`ram_short`]).
static RAM_SHORT_NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Since the start: spares released, of the card's and of the PC's memory;
/// and the seconds the RAM was short.
static SPARES: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// The bytes of the spares released: the card's, the PC memory's.
static SPARE_BYTES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The spares' counts last said, and when.
static SPARES_SAID: Mutex<([u64; 3], Option<std::time::Instant>)> = Mutex::new(([0; 3], None));
/// The shortest time between two INFO lines of the spares.
const SPARES_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether the RAM is short this second ([`RAM_SHORT_NOW`] kept), asked of
/// `left` only where the PC memory's spares may go back.
fn ram_short_for(trim: SpareTrim, left: impl FnOnce() -> Option<(u64, u64)>) -> bool {
    if trim != SpareTrim::All {
        return false;
    }
    let short = ram_short(RAM_SHORT_NOW.load(Ordering::Relaxed), left());
    RAM_SHORT_NOW.store(short, Ordering::Relaxed);
    short
}

/// Once a second (`crate::hostmem::second`): the spares that pressure makes
/// useless go back, as `LEONIDA_HEAP_SPARE_TRIM` says (comment above).
pub(crate) fn second() {
    keep_second((keep_on() || crate::texevents::arena_ahead()).then(ram_sample));
    let trim = spare_trim();
    if trim == SpareTrim::Off {
        return;
    }
    let card = card_idle_ms(crate::cardmem::figures());
    let short = ram_short_for(trim, ram_left);
    if short {
        SPARES[2].fetch_add(1, Ordering::Relaxed);
    }
    if card.is_some() || short {
        let now = crate::host::now_ms();
        let released: Vec<(usize, Heap)> = {
            let mut pools = pools();
            let mut out = Vec::new();
            for (kind, pool) in pools.iter_mut().enumerate() {
                let Some(idle) = spare_idle_ms(kind, card, short) else { continue };
                let growth = pool.growth;
                for slot in &mut pool.heaps {
                    if slot.as_ref().is_some_and(|h| h.empty() && spare_goes(growth, h.empty_since, now, idle))
                        && let Some(h) = slot.take()
                    {
                        out.push((kind, h));
                    }
                }
            }
            out
        };
        for (kind, h) in released {
            let i = usize::from(!on_card(kind));
            SPARES[i].fetch_add(1, Ordering::Relaxed);
            SPARE_BYTES[i].fetch_add(h.size, Ordering::Relaxed);
            release(kind, Some(h));
        }
    }
    spares_line(trim);
}

/// The INFO line of the spares released: where a count moved since the last
/// one, at most every [`SPARES_EVERY`].
fn spares_line(trim: SpareTrim) {
    let now: [u64; 3] = std::array::from_fn(|i| SPARES[i].load(Ordering::Relaxed));
    let mut said = SPARES_SAID.lock().unwrap_or_else(|e| e.into_inner());
    if now[..2] == said.0[..2] || said.1.is_some_and(|at| at.elapsed() < SPARES_EVERY) {
        return;
    }
    let mb = |i: usize| SPARE_BYTES[i].load(Ordering::Relaxed) >> 20;
    let pc = if trim == SpareTrim::All {
        format!("{} of the PC's memory ({} MB) released; RAM short {} s", now[1], mb(1), now[2])
    } else {
        "released; the PC memory's stay".to_owned()
    };
    tracing::info!(
        "placed buffers, spares under pressure (LEONIDA_HEAP_SPARE_TRIM) since the start: {} of the card's ({} MB), {pc}",
        now[0],
        mb(0),
    );
    *said = (now, Some(std::time::Instant::now()));
}

/// The piece a placed buffer lies in, given back when the host destroys the
/// buffer: private data of the buffer, a minimal COM object (its first
/// field the table of `IUnknown`'s three methods). Its bytes are counted in
/// `pool` (`crate::hostmem`) while it is taken.
#[repr(C)]
struct Piece {
    methods: &'static Methods,
    refs: AtomicU32,
    pool: crate::hostmem::Pool,
    kind: Kind,
    heap: usize,
    at: u64,
    len: u64,
}

#[repr(C)]
struct Methods {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

static METHODS: Methods = Methods { query: Piece::query, add_ref: Piece::add_ref, release: Piece::release };

/// The key of a [`Piece`] in a buffer's private data.
const KEY: GUID = GUID::from_u128(0x8f3a_2c51_6d0b_4e7a_9c14_5b2e_71d8_a6f3);

impl Piece {
    unsafe extern "system" fn query(this: *mut c_void, iid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        // SAFETY: the caller's pointers; `this` is a live `Piece`.
        unsafe {
            if !iid.is_null() && *iid == IUnknown::IID {
                Piece::add_ref(this);
                *out = this;
                return windows::Win32::Foundation::S_OK;
            }
            *out = std::ptr::null_mut();
        }
        windows::Win32::Foundation::E_NOINTERFACE
    }

    unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        unsafe { &*this.cast::<Piece>() }.refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn release(this: *mut c_void) -> u32 {
        // SAFETY: a live `Piece`.
        let left = unsafe { &*this.cast::<Piece>() }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            // SAFETY: the last reference: made by `Box::into_raw` in `buffer`.
            let piece = unsafe { Box::from_raw(this.cast::<Piece>()) };
            crate::hostmem::piece_back(piece.pool, piece.kind.place(), piece.len);
            give(piece.kind as usize, piece.heap, piece.at, piece.len);
        }
        left
    }
}

/// A buffer of `size` bytes of `kind` for `pool`, placed in a heap of ours,
/// starting in `state` with `flags`; `None` where it is too large for one
/// or no heap can be made (the caller makes a committed one, as before).
/// Its bytes are not zeroed.
#[track_caller]
pub(crate) fn buffer(
    device: &ID3D12Device,
    kind: Kind,
    pool: crate::hostmem::Pool,
    size: u64,
    state: D3D12_RESOURCE_STATES,
    flags: D3D12_RESOURCE_FLAGS,
) -> Option<ID3D12Resource> {
    let len = piece_len(size)?;
    let (heap, number, at) = take(device, kind, len)?;
    ahead(device, kind);
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size.max(1),
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a heap of ours and a piece of it nothing else lies in.
    let placed = unsafe { device.CreatePlacedResource(&heap, at, &desc, state, None, &mut made) };
    let Some(buffer) = placed.as_ref().ok().and(made) else {
        give(kind as usize, number, at, len);
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                error = ?placed.err(),
                size,
                kind = kind as usize,
                "a buffer could not be placed in a heap of ours: committed instead (said once)"
            );
        });
        return None;
    };
    let piece = Box::into_raw(Box::new(Piece {
        methods: &METHODS,
        refs: AtomicU32::new(1),
        pool,
        kind,
        heap: number,
        at,
        len,
    }));
    // SAFETY: a COM object of ours, its first field its method table; the
    // `IUnknown` made here owns the reference it was made with.
    let unknown = unsafe { IUnknown::from_raw(piece.cast()) };
    // SAFETY: a plain call on a live buffer; the host takes a reference of
    // its own, and releases it when it destroys the buffer.
    if unsafe { buffer.SetPrivateDataInterface(&KEY, &unknown) }.is_err() {
        // The piece is given back when `unknown` goes, right here: keep it
        // out of the heap instead, so that nothing else is placed in it
        // while this buffer lives.
        std::mem::forget(unknown);
        COUNT[2].fetch_add(1, Ordering::Relaxed);
    }
    // Counted while taken; a lost piece stays counted, as it stays taken.
    crate::hostmem::piece(pool, kind.place(), len);
    COUNT[0].fetch_add(1, Ordering::Relaxed);
    Some(buffer)
}

/// A piece of a heap of ours with no buffer placed in it: memory that tiles of a reserved
/// resource are mapped to (`crate::sparse`). Counted in its pool (`crate::hostmem`) while it is
/// held, and given back when it is dropped: its holder drops it only once no tile is mapped to
/// it and no submission that may use it is running, so a piece is never another buffer's while
/// the card may reach it through a mapping.
/// A piece that was one buffer's is another's only in a later submission: D3D12 needs no
/// aliasing barrier there ("the synchronization definition of ExecuteCommandLists is equivalent
/// to an aliasing barrier", `CreatePlacedResource`), and a buffer needs no initialization.
pub(crate) struct Tiles {
    heap: ID3D12Heap,
    number: usize,
    at: u64,
    len: u64,
    kind: Kind,
    pool: crate::hostmem::Pool,
}

// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Tiles {}
// SAFETY: as above.
unsafe impl Sync for Tiles {}

impl Tiles {
    /// The heap it lies in.
    pub(crate) fn heap(&self) -> &ID3D12Heap {
        &self.heap
    }

    /// Its offset in the heap, in bytes (on 64 KiB, a tile's size).
    pub(crate) fn at(&self) -> u64 {
        self.at
    }
}

impl Drop for Tiles {
    fn drop(&mut self) {
        crate::hostmem::piece_back(self.pool, self.kind.place(), self.len);
        put_back(self.kind as usize, self.number, self.at, self.len);
    }
}

/// A piece of `len` bytes (whole 64 KiB tiles, at most the largest piece a buffer is cut from)
/// of a heap of `kind` for `pool`, with no buffer in it; `None` where it is larger or no heap
/// has room and none can be made.
pub(crate) fn tiles(device: &ID3D12Device, kind: Kind, pool: crate::hostmem::Pool, len: u64) -> Option<Tiles> {
    if len == 0 || !len.is_multiple_of(STEP) || len > MOST {
        return None;
    }
    let kind = route(kind, pool, len, crate::perf_flags::card_heap_kinds());
    let (heap, number, at) = take(device, kind, len)?;
    crate::hostmem::piece(pool, kind.place(), len);
    Some(Tiles { heap, number, at, len, kind, pool })
}

/// The heaps of the card's memory now, for `crate::cardsave`'s line: for
/// [`Kind::Card`], [`Kind::CardFixed`] and [`Kind::CardGeometry`], their
/// number, their bytes and the bytes of their pieces taken.
pub(crate) fn card_heaps() -> [[u64; 3]; 3] {
    let pools = pools();
    [Kind::Card, Kind::CardFixed, Kind::CardGeometry].map(|kind| {
        pools[kind as usize].heaps.iter().flatten().fold([0; 3], |[n, bytes, taken], h| {
            [n + 1, bytes + h.size, taken + (h.size - h.free.bytes)]
        })
    })
}

/// For the line of `crate::made`: buffers placed and given back since the
/// start, pieces lost, heaps held, heaps released since the start.
pub(crate) fn counts() -> [u64; 5] {
    let heaps = pools().iter().map(|p| p.heaps.iter().flatten().count() as u64).sum();
    [
        COUNT[0].load(Ordering::Relaxed),
        COUNT[1].load(Ordering::Relaxed),
        COUNT[2].load(Ordering::Relaxed),
        heaps,
        COUNT[3].load(Ordering::Relaxed),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_heap_made_ahead_is_empty_and_holds_its_largest_piece_from_the_start() {
        let free = Free::first_taken(HEAP, 0);
        assert!(free.empty(HEAP));
        assert_eq!(free.fit(MOST), Some((0, HEAP)));
    }

    #[test]
    fn a_heap_is_made_ahead_only_below_a_quarter_free_ready_and_the_ram_not_short() {
        let asked = std::cell::Cell::new(0);
        let short = |s: bool| {
            let asked = &asked;
            move || {
                asked.set(asked.get() + 1);
                s
            }
        };
        assert!(ahead_wanted(Growth::Ready, 0, short(false)));
        assert!(ahead_wanted(Growth::Ready, HEAP / 4 - STEP, short(false)));
        // Room left: a quarter of a heap or more free in all.
        assert!(!ahead_wanted(Growth::Ready, HEAP / 4, short(false)));
        assert!(!ahead_wanted(Growth::Ready, HEAP, short(false)));
        // The RAM short: the spare trim would let it go.
        assert!(!ahead_wanted(Growth::Ready, 0, short(true)));
        // A pool that may not grow now.
        assert!(!ahead_wanted(Growth::RetryAfter { at: 1, streak: 1 }, 0, short(false)));
        assert!(!ahead_wanted(Growth::Unsupported, 0, short(false)));
        // Windows is asked only when the pool wants one.
        assert_eq!(asked.get(), 3);
    }

    #[test]
    fn only_upload_heaps_are_made_ahead() {
        assert!(ahead_kind(Kind::Upload));
        assert!(!ahead_kind(Kind::Card) && !ahead_kind(Kind::ReadBack) && !ahead_kind(Kind::Shared));
    }

    // Adapted from skuza-oss/vodka v0.7.2 (GPL-3.0-or-later).
    #[test]
    fn the_ram_is_short_under_two_gigabytes_until_both_figures_are_back_above_three() {
        let gib = 1u64 << 30;
        assert!(ram_short(false, Some((gib, 8 * gib))));
        assert!(ram_short(false, Some((8 * gib, gib))));
        assert!(!ram_short(false, Some((2 * gib, 2 * gib))));
        assert!(ram_short(true, Some((3 * gib, 3 * gib - 1))));
        assert!(!ram_short(true, Some((3 * gib, 3 * gib))));
        for before in [false, true] {
            assert_eq!(ram_short(before, None), before, "a failed query keeps the answer");
        }
    }

    const ALL: [Kind; KINDS] =
        [Kind::Card, Kind::Upload, Kind::ReadBack, Kind::Shared, Kind::CardFixed, Kind::CardGeometry];

    #[test]
    fn the_cards_heaps_are_sized_by_their_use_only_with_the_switch() {
        for kind in ALL {
            assert_eq!(heap_size_for(kind, false, || panic!("the card was asked of")), HEAP, "{kind:?}");
            for small in [false, true] {
                let size = heap_size_for(kind, true, || small);
                assert_eq!(size % STEP, 0);
                let largest = match kind {
                    Kind::CardFixed => FIXED_HEAP,
                    Kind::CardGeometry => GEOMETRY_CHUNK,
                    _ => MOST,
                };
                assert!(size >= largest, "{kind:?} holds the largest piece asked of it");
            }
        }
        assert_eq!(heap_size_for(Kind::Card, true, || true), 32 << 20);
        assert_eq!(heap_size_for(Kind::Card, true, || false), HEAP);
        assert_eq!(heap_size_for(Kind::CardGeometry, true, || true), 16 << 20);
        assert_eq!(heap_size_for(Kind::CardGeometry, true, || false), 32 << 20);
        for kind in [Kind::Upload, Kind::ReadBack, Kind::Shared] {
            assert_eq!(heap_size_for(kind, true, || true), HEAP);
        }
    }

    #[test]
    fn chunks_go_to_the_heaps_of_their_use_and_other_pieces_stay() {
        use crate::hostmem::Pool;
        for (kind, pool, len) in [
            (Kind::Card, Pool::RayTracing, STEP),
            (Kind::Card, Pool::Geometry, GEOMETRY_CHUNK),
            (Kind::Upload, Pool::Geometry, GEOMETRY_CHUNK),
        ] {
            assert_eq!(route(kind, pool, len, false), kind);
        }
        assert_eq!(route(Kind::Card, Pool::RayTracing, STEP, true), Kind::CardFixed);
        assert_eq!(route(Kind::Card, Pool::RayTracing, FIXED_HEAP, true), Kind::CardFixed);
        assert_eq!(route(Kind::Card, Pool::RayTracing, FIXED_HEAP + STEP, true), Kind::Card);
        assert_eq!(route(Kind::Card, Pool::Geometry, GEOMETRY_CHUNK, true), Kind::CardGeometry);
        assert_eq!(route(Kind::Card, Pool::Geometry, GEOMETRY_CHUNK - STEP, true), Kind::Card);
        assert_eq!(route(Kind::Card, Pool::Copies, GEOMETRY_CHUNK, true), Kind::Card);
        assert_eq!(route(Kind::Upload, Pool::Geometry, GEOMETRY_CHUNK, true), Kind::Upload);
        for shared in [false, true] {
            assert_eq!(structures_kind_for(FIXED_HEAP, shared, true), Some(Kind::CardFixed));
            assert_eq!(structures_kind_for(3 << 20, shared, false), Some(Kind::Card));
            assert_eq!(structures_kind_for(FIXED_HEAP + STEP, shared, true), None);
        }
        // A structure's own buffer under 4 MiB stays committed; a shared
        // 2 MiB slab takes half a fixed heap (LEONIDA_RT_SLAB_2M).
        assert_eq!(structures_kind_for(3 << 20, false, true), None);
        assert_eq!(structures_kind_for(2 << 20, false, true), None);
        assert_eq!(structures_kind_for(2 << 20, true, true), Some(Kind::CardFixed));
        assert_eq!(structures_kind_for((2 << 20) + 256, true, true), None);
        assert_eq!(structures_kind_for(2 << 20, true, false), Some(Kind::Card));
        assert_eq!(2 * (2 << 20), FIXED_HEAP, "two 2 MiB slabs fill one fixed heap");
    }

    #[test]
    fn every_kind_of_the_cards_memory_is_counted_and_trimmed_as_the_cards() {
        for (i, kind) in ALL.into_iter().enumerate() {
            assert_eq!(kind as usize, i);
            let card = matches!(kind, Kind::Card | Kind::CardFixed | Kind::CardGeometry);
            assert_eq!(on_card(i), card);
            assert_eq!(matches!(kind.place(), crate::hostmem::Place::Card), card);
            assert_eq!(spare_idle_ms(i, Some(7), false), card.then_some(7));
        }
    }

    #[test]
    fn the_cards_spare_goes_only_past_the_target_and_sooner_past_the_budget() {
        use crate::cardmem::Figures;
        let budget = 7u64 << 30;
        let f = Figures { budget, unplanned: budget, system: budget, margin: 0, used: 0 };
        assert_eq!(card_idle_ms(None), None);
        assert_eq!(card_idle_ms(Some(Figures { used: f.target() - 1, ..f })), None);
        assert_eq!(card_idle_ms(Some(Figures { used: f.target(), ..f })), Some(CARD_NEAR_IDLE_MS));
        assert_eq!(card_idle_ms(Some(Figures { used: budget, ..f })), Some(CARD_NEAR_IDLE_MS));
        assert_eq!(card_idle_ms(Some(Figures { used: budget + 1, ..f })), Some(CARD_OVER_IDLE_MS));
    }

    /// The automatic setting: short of RAM or not, the PC memory's spares
    /// stay, and Windows is not asked.
    #[test]
    fn only_the_variable_set_gives_the_pc_memorys_spares_back() {
        let pc = [Kind::Upload, Kind::ReadBack, Kind::Shared].map(|k| k as usize);
        for trim in [SpareTrim::Off, SpareTrim::Card] {
            let short = ram_short_for(trim, || panic!("the RAM was asked of with {trim:?}"));
            assert!(!short);
            for kind in pc {
                assert_eq!(spare_idle_ms(kind, Some(CARD_OVER_IDLE_MS), short), None, "{trim:?}");
            }
        }
        assert_eq!(spare_idle_ms(Kind::Card as usize, Some(CARD_NEAR_IDLE_MS), false), Some(CARD_NEAR_IDLE_MS));
        // Set to 1.
        assert!(ram_short_for(SpareTrim::All, || Some((1 << 30, 1 << 30))));
        for kind in pc {
            assert_eq!(spare_idle_ms(kind, None, true), Some(RAM_IDLE_MS));
        }
        assert!(!ram_short_for(SpareTrim::All, || Some((8 << 30, 8 << 30))));
        assert_eq!(spare_idle_ms(Kind::Card as usize, None, true), None);
    }

    #[test]
    fn a_spare_goes_only_once_idle_long_enough_and_while_its_pool_may_grow() {
        let idle = CARD_NEAR_IDLE_MS;
        assert!(!spare_goes(Growth::Ready, None, 50_000, idle), "a heap with a piece taken");
        assert!(!spare_goes(Growth::Ready, Some(1_000), 1_000 + idle - 1, idle));
        assert!(spare_goes(Growth::Ready, Some(1_000), 1_000 + idle, idle));
        assert!(!spare_goes(Growth::Unsupported, Some(1_000), 1_000 + idle, idle));
        let cooling = Growth::RetryAfter { at: 1_000 + idle + 1, streak: 1 };
        assert!(!spare_goes(cooling, Some(1_000), 1_000 + idle, idle));
        assert!(spare_goes(cooling, Some(1_000), 1_000 + idle + 1, idle));
    }

    // Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
    #[test]
    fn a_heap_refused_for_want_of_memory_is_tried_again_a_second_later() {
        let oom = Some(HRESULT(crate::object::E_OUTOFMEMORY));
        let cooling = Growth::Ready.failed(oom, 100, true);
        assert_eq!(cooling, Growth::RetryAfter { at: 100 + RETRY_MS, streak: 1 });
        assert!(!cooling.allowed(100 + RETRY_MS - 1));
        assert!(cooling.allowed(100 + RETRY_MS));
        // Refused again: twice as long.
        assert_eq!(cooling.failed(oom, 1200, true), Growth::RetryAfter { at: 1200 + 2 * RETRY_MS, streak: 2 });
        // Another error (a lost device), or the switch off: no heap of the kind again.
        let lost = Some(HRESULT(0x887A_0005_u32 as i32));
        assert_eq!(Growth::Ready.failed(lost, 100, true), Growth::Unsupported);
        assert_eq!(cooling.failed(lost, 1200, true), Growth::Unsupported);
        assert_eq!(Growth::Ready.failed(None, 100, true), Growth::Unsupported);
        assert_eq!(Growth::Ready.failed(oom, 100, false), Growth::Unsupported);
        assert_eq!(Growth::Unsupported.failed(oom, 100, true), Growth::Unsupported);
        assert!(!Growth::Unsupported.allowed(u64::MAX));
        assert!(Growth::Ready.allowed(0));
    }

    #[test]
    fn refusals_in_a_row_wait_twice_as_long_up_to_thirty_seconds() {
        let waits: Vec<u64> = (1..=8).map(retry_delay).collect();
        assert_eq!(waits, [1_000, 2_000, 4_000, 8_000, 16_000, 30_000, 30_000, 30_000]);
        assert_eq!(retry_delay(u32::MAX), RETRY_MOST_MS);
        // A streak kept through refusals, the wait capped.
        let oom = Some(HRESULT(crate::object::E_OUTOFMEMORY));
        let mut g = Growth::Ready;
        for (i, now) in (0..10u64).map(|i| (i, i * 100_000)) {
            g = g.failed(oom, now, true);
            let streak = i as u32 + 1;
            assert_eq!(g, Growth::RetryAfter { at: now + retry_delay(streak), streak });
        }
    }

    // Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later).
    #[test]
    fn heap_names_tell_kinds_and_reused_slots_apart() {
        let mut generations = std::collections::HashSet::new();
        for (kind, label) in [
            (Kind::Card, "Card"),
            (Kind::Upload, "Upload"),
            (Kind::ReadBack, "ReadBack"),
            (Kind::Shared, "Shared"),
            (Kind::Card, "Card"), // a heap made again in the same slot
        ] {
            let name = heap_name(kind, HEAP);
            let (prefix, rest) = name.split_once(" gen=").unwrap();
            assert_eq!(prefix, format!("placed buffer heap {label}"));
            let (generation, bytes) = rest.split_once(" bytes=").unwrap();
            assert_eq!(bytes.parse::<u64>().unwrap(), HEAP);
            assert!(generations.insert(generation.parse::<u64>().unwrap()));
        }
    }

    #[test]
    fn a_piece_is_whole_steps_up_to_the_largest() {
        assert_eq!(piece_len(0), Some(STEP));
        assert_eq!(piece_len(STEP + 1), Some(2 * STEP));
        assert_eq!(piece_len(MOST - 1), Some(MOST));
        assert_eq!(piece_len(MOST), Some(MOST));
        // Larger buffers are committed, not placed.
        assert_eq!(piece_len(MOST + 1), None);
    }

    /// A heap as large as its largest piece: that piece fills it and
    /// leaves no free piece behind.
    #[test]
    fn a_heap_filled_by_one_piece_is_empty_once_it_is_back() {
        let mut free = Free::first_taken(MOST, MOST);
        assert!(free.pieces.is_empty());
        assert!(!free.empty(MOST));
        assert_eq!(free.fit(STEP), None);
        free.give_back(0, MOST);
        assert!(free.empty(MOST));
        assert_eq!(free.pieces.iter().collect::<Vec<_>>(), [(&0, &MOST)]);
    }

    #[test]
    fn a_heap_is_empty_only_after_its_last_piece_is_back() {
        let mut free = Free::first_taken(HEAP, STEP);
        let mut taken = vec![(0, STEP)];
        for len in [3 * STEP, 8 * STEP, 100 * STEP] {
            let (at, n) = free.fit(len).expect("room");
            free.take(at, n, len);
            taken.push((at, len));
        }
        // The rest of the heap, so that no byte is free.
        let (at, n) = free.fit(STEP).expect("room");
        free.take(at, n, n);
        taken.push((at, n));
        assert_eq!(free.bytes, 0);
        // Back out of order, the last one between two free pieces.
        for &i in &[0, 2, 4, 1] {
            let (at, len) = taken[i];
            free.give_back(at, len);
            assert!(!free.empty(HEAP));
        }
        let (at, len) = taken[3];
        free.give_back(at, len);
        assert!(free.empty(HEAP));
        assert_eq!(free.pieces.iter().collect::<Vec<_>>(), [(&0, &HEAP)]);
    }

    #[test]
    fn the_spares_follow_the_video_budget_and_the_ram_as_the_source_does() {
        let gib = 1u64 << 30;
        // Not short: all eight, whatever was before.
        assert_eq!(keep_spares(false, None, None, 0), KEEP_MAX);
        // Past three quarters of the budget: none, short RAM or not.
        assert_eq!(keep_spares(false, None, Some([0, 0, 100, 76]), 1), 0);
        assert_eq!(keep_spares(true, Some((8 * gib, 8 * gib)), Some([0, 0, 100, 76]), KEEP_MAX), 0);
        assert_eq!(keep_spares(false, None, Some([0, 0, 100, 75]), 1), KEEP_MAX);
        assert_eq!(keep_spares(false, None, Some([0, 0, 0, 76]), 1), KEEP_MAX, "no budget known");
        // Short RAM: one while both headrooms are at 1 GiB, none under.
        assert_eq!(keep_spares(true, Some((gib, 8 * gib)), None, KEEP_MAX), 1);
        assert_eq!(keep_spares(true, Some((8 * gib, gib - 1)), None, KEEP_MAX), 0);
        // A failed sample never relaxes a limit.
        assert_eq!(keep_spares(true, None, None, 0), 0);
        assert_eq!(keep_spares(true, None, None, 1), 1);
        assert_eq!(keep_spares(true, None, None, KEEP_MAX), 1);
    }

    #[test]
    fn an_empty_heap_goes_back_by_the_limit_and_the_idle_time() {
        let idle = KEEP_IDLE_MS;
        // Limit 0: all go. Limit 1: all but the newest, which goes when idle.
        assert!(trim_upload(1, Some(20), 20, 0, true));
        assert!(trim_upload(2, Some(20), 20, 1, false));
        assert!(!trim_upload(2, Some(20), 20, 1, true));
        assert!(trim_upload(1, Some(20), idle + 20, 1, true));
        // Room for more: only past two empty ones, and idle.
        assert!(!trim_upload(3, Some(20), idle + 19, KEEP_MAX, false));
        assert!(trim_upload(3, Some(20), idle + 20, KEEP_MAX, false));
        assert!(!trim_upload(2, Some(20), idle + 20, KEEP_MAX, false));
    }

    #[test]
    fn an_emptied_heap_is_let_go_by_the_limit() {
        assert_eq!(retire_on_return(0, 4, [2].into_iter()), Some(4));
        assert_eq!(retire_on_return(1, 4, [2].into_iter()), Some(2));
        assert_eq!(retire_on_return(1, 4, std::iter::empty()), None);
        assert_eq!(retire_on_return(KEEP_MAX, 8, 0..8), Some(8));
        assert_eq!(retire_on_return(KEEP_MAX, 7, 0..7), None);
    }

    #[test]
    fn with_the_switch_off_an_emptied_heap_goes_as_before_whatever_the_limit() {
        // The rule before: the only empty heap stays, with another empty
        // one the returned heap goes; a limit set by pressure does not count.
        for limit in [0, 1, 2, KEEP_MAX] {
            assert_eq!(retire_after_put_back(false, limit, 3, true, std::iter::empty()), None);
            assert_eq!(retire_after_put_back(false, limit, 3, true, [1].into_iter()), Some(3));
            assert_eq!(retire_after_put_back(false, limit, 3, true, [1, 2, 5].into_iter()), Some(3));
            // A heap that is not empty is never let go.
            assert_eq!(retire_after_put_back(false, limit, 3, false, [1].into_iter()), None);
            assert_eq!(retire_after_put_back(true, limit, 3, false, [1].into_iter()), None);
        }
        // With it on, a heap beside others is kept below the limit.
        assert_eq!(retire_after_put_back(true, KEEP_MAX, 3, true, [1].into_iter()), None);
    }
}
