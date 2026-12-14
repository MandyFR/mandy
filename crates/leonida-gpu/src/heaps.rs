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
//! byte before it is read too. With `LEONIDA_RT_TILE_HEAPS` on (off by
//! default), ray tracing's pieces of the card lie in small heaps of their own
//! ([`Kind::CardTiles`], [`TILE_HEAP`]): they live long and are let go in no
//! order, and among the frame's buffers they kept the card's heaps from ever
//! emptying.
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
//! submission may use it. With `LEONIDA_CARD_SPARE_IDLE_S` set (off by
//! default), the card's spare goes back too once it has stood empty that
//! many seconds while the card's use is at the layer's target on a card of a
//! tight budget ([`trim_idle_spare`]).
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

/// A heap's size, and the largest buffer cut from one (larger ones are
/// committed, as before).
const HEAP: u64 = 128 << 20;
const MOST: u64 = 32 << 20;

/// A heap's size for [`Kind::CardTiles`]. Its pieces are ray tracing's
/// structures' tiles (64 KiB) and the positions' pool's chunks (1 MiB,
/// `crate::sparse`), let go in no order and never moved, so a heap goes back
/// only once its last piece does: small heaps empty sooner.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), `FIXED_TILE_HEAP`.
const TILE_HEAP: u64 = 4 << 20;

/// How many [`Kind`]s there are.
const KINDS: usize = 5;

/// `LEONIDA_RT_TILE_HEAPS`: ray tracing's pieces of the card in heaps of
/// their own ([`tile_kind`]). Off by default; read once for the run.
fn rt_tile_heaps() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_RT_TILE_HEAPS");
        if on {
            tracing::info!(
                "placed buffers: ray tracing's pieces of the card lie in heaps of {} MiB of their own (LEONIDA_RT_TILE_HEAPS)",
                TILE_HEAP >> 20
            );
        }
        on
    })
}

/// The kind a piece of `len` bytes for `pool`, asked of `kind`, is taken
/// from: with `on` (`LEONIDA_RT_TILE_HEAPS`), ray tracing's pieces of the
/// card that fit one go to [`Kind::CardTiles`]; anything else, and
/// everything with the switch off, as asked.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), `fixed_kind`.
fn tile_kind(on: bool, kind: Kind, pool: crate::hostmem::Pool, len: u64) -> Kind {
    match kind {
        Kind::Card if on && matches!(pool, crate::hostmem::Pool::RayTracing) && len <= TILE_HEAP => Kind::CardTiles,
        kind => kind,
    }
}

/// A new heap's size for `kind`.
fn heap_size(kind: Kind) -> u64 {
    if kind == Kind::CardTiles { TILE_HEAP } else { HEAP }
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
    /// The card's memory for ray tracing's pieces ([`Tiles`] of
    /// `crate::sparse`), in heaps of [`TILE_HEAP`] apart from the buffers a
    /// frame makes. Chosen by [`tiles`] only, with `LEONIDA_RT_TILE_HEAPS`
    /// ([`tile_kind`]); callers ask for [`Kind::Card`].
    CardTiles = 4,
}

impl Kind {
    /// Where its heaps lie, for `crate::hostmem`.
    fn place(self) -> crate::hostmem::Place {
        if self.on_card() { crate::hostmem::Place::Card } else { crate::hostmem::Place::Pc }
    }

    /// Whether its heaps are in the card's own memory.
    fn on_card(self) -> bool {
        matches!(self, Kind::Card | Kind::CardTiles)
    }

    /// The kind of `POOLS`' entry `k`.
    fn of(k: usize) -> Kind {
        match k {
            0 => Kind::Card,
            1 => Kind::Upload,
            2 => Kind::ReadBack,
            3 => Kind::Shared,
            _ => Kind::CardTiles,
        }
    }
}

struct Heap {
    heap: ID3D12Heap,
    free: Free,
    /// Its bytes, as made ([`heap_size`]).
    size: u64,
    /// When its last piece came back (`crate::host::now_ms`), while it stays
    /// empty; `None` while a piece is taken.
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
    /// Said once: no more heaps of this kind can be made.
    refused: bool,
}
// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Pool {}

static POOLS: Mutex<[Pool; KINDS]> = Mutex::new([const { Pool { heaps: Vec::new(), refused: false } }; KINDS]);

/// Buffers placed, buffers given back, pieces lost (a buffer that took no
/// private data), heaps released, of them the card's spares given back for
/// standing empty ([`trim_idle_spare`]).
static COUNT: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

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
                let h = h.as_ref()?;
                let (at, n) = h.free.fit(len)?;
                Some((h.free.bytes, i, at, n))
            })
            .min_by_key(|&(free, ..)| free);
        if let Some((_, i, at, n)) = fullest
            && let Some(h) = pool.heaps[i].as_mut()
        {
            h.free.take(at, n, len);
            h.empty_since = None;
            return Some((h.heap.clone(), i, at));
        }
        if pool.refused {
            return None;
        }
    }
    let size = heap_size(kind);
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: size,
        Properties: match kind {
            Kind::Card | Kind::CardTiles => D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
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
    let Some(heap) = made.ok().and(heap) else {
        let mut pools = pools();
        let pool = &mut pools[kind as usize];
        if !pool.refused {
            pool.refused = true;
            tracing::warn!(kind = kind as usize, "no heap for placed buffers: buffers of this kind are committed from now on");
        }
        return None;
    };
    crate::made::at("heap of placed buffers", size);
    crate::hostmem::heap_of_pieces(kind.place(), size);
    crate::residency::set_heap(
        device,
        &heap,
        if kind.on_card() { crate::residency::Priority::Critical } else { crate::residency::Priority::Low },
    );
    crate::host::name(&heap, || "a heap of placed buffers".into());
    let made = Heap {
        heap: heap.clone(),
        free: Free::first_taken(size, len),
        size,
        empty_since: None,
    };
    let mut pools = pools();
    let pool = &mut pools[kind as usize];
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
        if !h.empty() {
            return;
        }
        h.empty_since = Some(crate::host::now_ms());
        let other_empty = pool.heaps.iter().enumerate().any(|(i, h)| i != heap && h.as_ref().is_some_and(Heap::empty));
        if other_empty { pool.heaps[heap].take() } else { None }
    };
    release(Kind::of(kind), released);
}

/// A heap taken out of `POOLS`, released after the lock is let go: the
/// host's release of the heap.
fn release(kind: Kind, released: Option<Heap>) {
    if let Some(h) = released {
        crate::hostmem::heap_of_pieces_gone(kind.place(), h.size);
        COUNT[3].fetch_add(1, Ordering::Relaxed);
        drop(h);
    }
}

/// `LEONIDA_CARD_SPARE_IDLE_S`'s `value` in milliseconds: a whole number of
/// seconds, at least 1 (5 gives the source's behaviour). `None` (unset, 0,
/// or not a number): the card's spare is kept, as before.
fn spare_idle_ms(value: Option<&str>) -> Option<u64> {
    let s: u64 = value?.trim().parse().ok()?;
    (s > 0).then(|| s.saturating_mul(1000))
}

/// Whether the card's empty spare goes back ([`trim_idle_spare`]): only with
/// an idle time asked for (`idle`, ms), on a card of a tight budget whose
/// use is at the layer's target (`pressed`), for a heap empty since
/// `empty_since` (ms) that long by `now`.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), `spare_idle`.
fn spare_goes_back(idle: Option<u64>, pressed: bool, empty_since: Option<u64>, now: u64) -> bool {
    let (Some(idle), Some(since)) = (idle, empty_since) else { return false };
    pressed && now.saturating_sub(since) >= idle
}

/// Once a second (`crate::host`'s sweep): with `LEONIDA_CARD_SPARE_IDLE_S`
/// set, gives the card's empty spare heap back once it has stood empty that
/// long while the card's budget is tight and its use at the layer's target
/// (`crate::cardmem`). Nothing is read without the switch.
///
/// An empty heap holds no piece, and a piece comes back only once no
/// submission may still use it (module comment), the rule `put_back`
/// releases a second empty heap by. The look and the taking out are under
/// `POOLS`: a take at the same time either cut from it first (no longer
/// empty, its time cleared) or finds it gone and makes a heap.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), `trim_idle_card_spare`.
pub(crate) fn trim_idle_spare() {
    let Some(idle) = spare_idle() else { return };
    let pressed =
        crate::cardmem::tight_budget() && crate::cardmem::figures().is_some_and(|f| f.used >= f.target());
    if !pressed {
        return;
    }
    let now = crate::host::now_ms();
    let released = {
        let mut pools = pools();
        pools[Kind::Card as usize]
            .heaps
            .iter_mut()
            .find(|h| h.as_ref().is_some_and(|h| h.empty() && spare_goes_back(Some(idle), pressed, h.empty_since, now)))
            .and_then(Option::take)
    };
    if released.is_some() {
        COUNT[4].fetch_add(1, Ordering::Relaxed);
    }
    release(Kind::Card, released);
}

/// `LEONIDA_CARD_SPARE_IDLE_S` read once for the run ([`spare_idle_ms`]).
fn spare_idle() -> Option<u64> {
    static IDLE: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *IDLE.get_or_init(|| {
        let value = std::env::var("LEONIDA_CARD_SPARE_IDLE_S").ok();
        let idle = spare_idle_ms(value.as_deref());
        match (&value, idle) {
            (Some(_), Some(ms)) => tracing::info!(
                "placed buffers: the card's empty spare heap goes back after {} s empty while the card's use is at the \
                 target on a tight budget (LEONIDA_CARD_SPARE_IDLE_S)",
                ms / 1000
            ),
            (Some(v), None) if !v.trim().is_empty() && v.trim() != "0" => tracing::warn!(
                "LEONIDA_CARD_SPARE_IDLE_S={v:?} is not a number of seconds above 0: the card's spare heap is kept"
            ),
            _ => {}
        }
        idle
    })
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
    let kind = tile_kind(rt_tile_heaps(), kind, pool, len);
    let (heap, number, at) = take(device, kind, len)?;
    crate::hostmem::piece(pool, kind.place(), len);
    Some(Tiles { heap, number, at, len, kind, pool })
}

/// One kind's heaps as they stand, for [`second`]'s line.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct KindFigures {
    /// Heaps alive and their bytes.
    heaps: u64,
    bytes: u64,
    /// Their free bytes (pieces not taken), the empty heaps' among them.
    free: u64,
    /// Of them, heaps with every piece free (the spares kept).
    empty: u64,
}

/// The heaps of each kind, as they stand.
fn kind_figures() -> [KindFigures; KINDS] {
    let pools = pools();
    std::array::from_fn(|k| {
        let mut f = KindFigures::default();
        for h in pools[k].heaps.iter().flatten() {
            f.heaps += 1;
            f.bytes += h.size;
            f.free += h.free.bytes;
            f.empty += u64::from(h.empty());
        }
        f
    })
}

/// The line [`second`] writes: the card's heaps of placed buffers in all,
/// the part of ray tracing's tile heaps, the empty heaps kept and the
/// spares given back, with the two switches' states.
fn line_text(f: &[KindFigures; KINDS], given_back: u64, tile_heaps: bool, idle: Option<u64>) -> String {
    let mb = |b: u64| b >> 20;
    let (card, tiles) = (f[Kind::Card as usize], f[Kind::CardTiles as usize]);
    let pc_empty: u64 = [Kind::Upload, Kind::ReadBack, Kind::Shared].iter().map(|&k| f[k as usize].empty).sum();
    format!(
        "placed-buffer heaps on the card: {} MiB in {} heaps (placed {}, free inside {}); of them ray tracing's tile \
         heaps {} MiB in {} (placed {}); empty heaps kept: card {}, ray tracing tiles {}, PC memory {}; card spares \
         given back after standing empty: {} (LEONIDA_RT_TILE_HEAPS={}, LEONIDA_CARD_SPARE_IDLE_S={})",
        mb(card.bytes + tiles.bytes),
        card.heaps + tiles.heaps,
        mb(card.bytes + tiles.bytes - card.free - tiles.free),
        mb(card.free + tiles.free),
        mb(tiles.bytes),
        tiles.heaps,
        mb(tiles.bytes - tiles.free),
        card.empty,
        tiles.empty,
        pc_empty,
        given_back,
        if tile_heaps { "on" } else { "off" },
        match idle {
            Some(ms) => format!("{} s", ms / 1000),
            None => "off".to_owned(),
        }
    )
}

/// What [`second`] compares to say whether the heaps changed: heaps and
/// bytes of the card's two kinds, the empty heaps kept and the spares given
/// back (what is placed inside moves every frame and is left out).
fn line_key(f: &[KindFigures; KINDS], given_back: u64) -> [u64; 6] {
    let (card, tiles) = (f[Kind::Card as usize], f[Kind::CardTiles as usize]);
    let empty: u64 = f.iter().map(|k| k.empty).sum();
    [card.bytes, card.heaps, tiles.bytes, tiles.heaps, empty, given_back]
}

/// Between two lines of [`second`] at least; with no change, a line still
/// every [`LINE_STILL_MS`].
const LINE_MS: u64 = 5_000;
const LINE_STILL_MS: u64 = 60_000;

/// Whether [`second`] writes its line at `now` (ms), the last written at
/// `last` (`None`: none yet), its figures `changed` since.
fn line_due(now: u64, last: Option<u64>, changed: bool) -> bool {
    match last {
        None => true,
        Some(last) => {
            let since = now.saturating_sub(last);
            since >= LINE_STILL_MS || (changed && since >= LINE_MS)
        }
    }
}

/// Once a second (`crate::host`'s sweep): an info line, in every build, on
/// the card's heaps of placed buffers (`line_text`), when they changed, at
/// most every [`LINE_MS`], and every [`LINE_STILL_MS`] while they stay.
pub(crate) fn second() {
    static LAST: Mutex<Option<(u64, [u64; 6])>> = Mutex::new(None);
    let now = crate::host::now_ms();
    let figures = kind_figures();
    let given_back = COUNT[4].load(Ordering::Relaxed);
    let key = line_key(&figures, given_back);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let changed = last.is_none_or(|(_, k)| k != key);
        if !line_due(now, last.map(|(at, _)| at), changed) {
            return;
        }
        *last = Some((now, key));
    }
    tracing::info!("{}", line_text(&figures, given_back, rt_tile_heaps(), spare_idle()));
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

    use crate::hostmem::{POOLS as ACCOUNT_POOLS, Pool as AccountPool};

    const ALL_KINDS: [Kind; KINDS] = [Kind::Card, Kind::Upload, Kind::ReadBack, Kind::Shared, Kind::CardTiles];

    #[test]
    fn the_kinds_are_numbered_as_the_pools_and_the_tile_heaps_lie_on_the_card() {
        for (k, kind) in ALL_KINDS.iter().enumerate() {
            assert_eq!(*kind as usize, k);
            assert_eq!(Kind::of(k), *kind);
        }
        assert!(Kind::CardTiles.on_card() && Kind::Card.on_card());
        assert!(!Kind::Upload.on_card() && !Kind::ReadBack.on_card() && !Kind::Shared.on_card());
        assert!(matches!(Kind::CardTiles.place(), crate::hostmem::Place::Card));
        // A tile heap holds whole steps, the positions' pool's 1 MiB chunks
        // several to a heap; the other kinds keep today's size.
        assert_eq!(heap_size(Kind::CardTiles), TILE_HEAP);
        assert!(TILE_HEAP.is_multiple_of(STEP) && TILE_HEAP >= 4 * (1 << 20) && TILE_HEAP < HEAP);
    }

    #[test]
    fn with_the_switch_ray_tracing_tiles_go_to_their_own_heaps() {
        // The structures' single tiles and the positions' pool's chunks.
        for len in [STEP, 1 << 20, TILE_HEAP] {
            assert_eq!(tile_kind(true, Kind::Card, AccountPool::RayTracing, len), Kind::CardTiles, "{len}");
        }
        // Larger than a tile heap: the card's heaps, as before.
        assert_eq!(tile_kind(true, Kind::Card, AccountPool::RayTracing, TILE_HEAP + STEP), Kind::Card);
        assert_eq!(tile_kind(true, Kind::Card, AccountPool::RayTracing, MOST), Kind::Card);
        // Streamed geometry's chunks and every other pool keep the card's heaps.
        for pool in ACCOUNT_POOLS {
            if !matches!(pool, AccountPool::RayTracing) {
                assert_eq!(tile_kind(true, Kind::Card, pool, 1 << 20), Kind::Card);
            }
        }
        // Not the card: as asked.
        for kind in [Kind::Upload, Kind::ReadBack, Kind::Shared] {
            assert_eq!(tile_kind(true, kind, AccountPool::RayTracing, STEP), kind);
        }
    }

    /// Both switches off: every piece is taken from the kind asked, every
    /// heap made is today's size, and no spare goes back for standing empty.
    #[test]
    fn with_the_switches_off_nothing_changes() {
        for kind in [Kind::Card, Kind::Upload, Kind::ReadBack, Kind::Shared] {
            assert_eq!(heap_size(kind), HEAP);
            for pool in ACCOUNT_POOLS {
                for len in [STEP, 1 << 20, TILE_HEAP, MOST] {
                    assert_eq!(tile_kind(false, kind, pool, len), kind);
                }
            }
        }
        for v in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert_eq!(spare_idle_ms(v), None);
        }
        assert!(!spare_goes_back(None, true, Some(0), u64::MAX));
    }

    #[test]
    fn the_spare_idle_time_is_whole_seconds_or_never() {
        assert_eq!(spare_idle_ms(Some("five")), None);
        assert_eq!(spare_idle_ms(Some("-5")), None);
        assert_eq!(spare_idle_ms(Some("5")), Some(5_000));
        assert_eq!(spare_idle_ms(Some(" 30 ")), Some(30_000));
    }

    #[test]
    fn the_spare_goes_back_after_the_delay_only_under_pressure() {
        let idle = spare_idle_ms(Some("5"));
        // Asked, at the target on a tight budget, empty 5 s: back.
        assert!(spare_goes_back(idle, true, Some(1_000), 6_000));
        assert!(spare_goes_back(idle, true, Some(1_000), 60_000));
        // Not long enough yet.
        assert!(!spare_goes_back(idle, true, Some(1_000), 5_999));
        assert!(!spare_goes_back(idle, true, Some(6_000), 6_000));
        // Not under pressure: kept, however long.
        assert!(!spare_goes_back(idle, false, Some(1_000), 60_000));
        // Not empty (a piece taken clears the time).
        assert!(!spare_goes_back(idle, true, None, 60_000));
        // A clock read before the time was set does not wrap.
        assert!(!spare_goes_back(idle, true, Some(6_000), 1_000));
    }

    /// A tile heap fills with 1 MiB chunks and 64 KiB tiles let go in any
    /// order, and is empty (its whole size free) once the last is back.
    #[test]
    fn a_tile_heap_empties_once_its_last_chunk_is_back() {
        let mut free = Free::first_taken(TILE_HEAP, 1 << 20);
        let mut taken = vec![(0, 1 << 20)];
        for len in [STEP, 1 << 20, STEP, 1 << 20] {
            let (at, n) = free.fit(len).expect("room");
            assert!(at.is_multiple_of(STEP));
            free.take(at, n, len);
            taken.push((at, len));
        }
        for &(at, len) in taken.iter().rev().skip(1) {
            free.give_back(at, len);
            assert!(!free.empty(TILE_HEAP));
        }
        free.give_back(taken[taken.len() - 1].0, taken[taken.len() - 1].1);
        assert!(free.empty(TILE_HEAP));
        assert_eq!(free.pieces.iter().collect::<Vec<_>>(), [(&0, &TILE_HEAP)]);
    }

    #[test]
    fn the_line_says_the_card_heaps_the_tile_part_and_the_spares() {
        let mut f = [KindFigures::default(); KINDS];
        f[Kind::Card as usize] = KindFigures { heaps: 12, bytes: 12 * HEAP, free: 300 << 20, empty: 1 };
        f[Kind::CardTiles as usize] = KindFigures { heaps: 39, bytes: 39 * TILE_HEAP, free: 20 << 20, empty: 1 };
        f[Kind::Upload as usize] = KindFigures { heaps: 2, bytes: 2 * HEAP, free: HEAP, empty: 1 };
        assert_eq!(
            line_text(&f, 3, true, Some(5_000)),
            "placed-buffer heaps on the card: 1692 MiB in 51 heaps (placed 1372, free inside 320); of them ray tracing's \
             tile heaps 156 MiB in 39 (placed 136); empty heaps kept: card 1, ray tracing tiles 1, PC memory 1; card \
             spares given back after standing empty: 3 (LEONIDA_RT_TILE_HEAPS=on, LEONIDA_CARD_SPARE_IDLE_S=5 s)"
        );
        let off = line_text(&[KindFigures::default(); KINDS], 0, false, None);
        assert!(off.ends_with("(LEONIDA_RT_TILE_HEAPS=off, LEONIDA_CARD_SPARE_IDLE_S=off)"), "{off}");
        // What is placed inside moves every frame: not a change.
        let mut moved = f;
        moved[Kind::Card as usize].free -= STEP;
        assert_eq!(line_key(&f, 3), line_key(&moved, 3));
        let mut grown = f;
        grown[Kind::Card as usize].heaps += 1;
        grown[Kind::Card as usize].bytes += HEAP;
        assert_ne!(line_key(&f, 3), line_key(&grown, 3));
        assert_ne!(line_key(&f, 3), line_key(&f, 4));
    }

    #[test]
    fn the_line_is_written_on_a_change_at_most_every_five_seconds() {
        assert!(line_due(0, None, false));
        assert!(!line_due(4_999, Some(0), true));
        assert!(line_due(5_000, Some(0), true));
        assert!(!line_due(59_999, Some(0), false));
        assert!(line_due(60_000, Some(0), false));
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
}
