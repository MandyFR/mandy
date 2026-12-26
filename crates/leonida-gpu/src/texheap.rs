//! Host textures for the textures the title places, cut from heaps that
//! stay.
//!
//! A committed texture is an allocation of the graphics kernel's on
//! Microsoft's runtime, and the title places textures by the thousand a
//! second while it streams: a capture of a drive had 171,774 of them in
//! 150 s at 0.31 ms each on the title's render thread, 72% of the time of
//! its long frames. A texture placed in a heap that
//! is there already asks the kernel for nothing.
//!
//! The heaps and their pieces are D3D12 Memory Allocator's (`d3d12ma/`,
//! built by `build.rs`), behind the functions here: heaps of [`BLOCK`]
//! bytes in two pools of the layer's, by what they may hold
//! (`d3d12ma/shim.cpp` has why the pools are the layer's and their heaps of
//! one size), and a piece taken back when the host destroys the texture
//! placed in it (the piece is the texture's private data).
//!
//! Whether a heap may be made for a texture is the budget's word
//! (`crate::cardmem::may_grow`): while the card's use with one more heap is
//! at or under the target, it may; from there a texture takes free space of
//! the heaps there are, which `crate::mips` holds free by dropping kept
//! textures. A texture that finds no room there has a heap made all the
//! same, counted: it is one the title shows. A texture larger than a heap
//! has a heap of its own, counted.
//!
//! A texture that takes 128 KiB or less at the default 64 KiB is placed
//! on 4 KiB instead where the host allows it and it then takes less
//! (`d3d12ma/shim.cpp` `on_4k`): the title streams tens of thousands of
//! textures smaller than 64 KiB, and at the default each takes that. They
//! have heaps of their own, so that their coming and going leaves the
//! larger textures' heaps whole spaces.
//! Counted with the budget's line (`crate::cardmem`).
//!
//! The layer lets a texture go only once the submissions that name
//! it have finished, so a piece is not taken again while the card may use
//! it. A piece holds what the texture before it held: the levels a
//! placement shows are uploaded before they are read
//! (`crate::texevents`).

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
use windows::core::{HRESULT, Interface};

unsafe extern "C" {
    fn leonida_d3d12ma_create(
        device: *mut c_void,
        adapter: *mut c_void,
        block: u64,
        flags: u32,
        heaps: *mut *mut c_void,
    ) -> HRESULT;
    fn leonida_d3d12ma_texture(
        heaps: *mut c_void,
        device: *mut c_void,
        desc: *const D3D12_RESOURCE_DESC,
        state: i32,
        grow: i32,
        texture: *mut *mut c_void,
        bytes: *mut u64,
        how: *mut u32,
        saved: *mut u64,
    ) -> HRESULT;
    fn leonida_d3d12ma_bytes(heaps: *mut c_void, all: *mut u64, taken: *mut u64);
    fn leonida_d3d12ma_blocks(heaps: *mut c_void, mask: u32, count: *mut u64, bytes: *mut u64, taken: *mut u64);
    fn leonida_d3d12ma_info_counts(heaps: *mut c_void, hits: *mut u64, asked: *mut u64);
    #[cfg(test)]
    fn leonida_d3d12ma_info_key_equal(a: *const D3D12_RESOURCE_DESC, b: *const D3D12_RESOURCE_DESC) -> i32;
    #[cfg(test)]
    fn leonida_d3d12ma_test_cache_new() -> *mut c_void;
    #[cfg(test)]
    fn leonida_d3d12ma_test_cache_free(cache: *mut c_void);
    #[cfg(test)]
    fn leonida_d3d12ma_test_cache_get(
        cache: *mut c_void,
        desc: *const D3D12_RESOURCE_DESC,
        size: u64,
        alignment: u64,
        out: *mut windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_ALLOCATION_INFO,
    ) -> i32;
    #[cfg(test)]
    fn leonida_d3d12ma_test_cache_len(cache: *mut c_void) -> u64;
    #[cfg(test)]
    fn leonida_d3d12ma_info_kept() -> u64;
    #[cfg(test)]
    fn leonida_d3d12ma_test_two_holes(strategy: u32, alignment: u64, offset: *mut u64, walked: *mut u64) -> i32;
    #[cfg(test)]
    fn leonida_d3d12ma_test_replay(
        narrow: i32,
        seed: u64,
        strategy: u32,
        steps: u32,
        out: *mut u64,
        cap: u32,
        narrowed: *mut u64,
    ) -> u32;
    fn leonida_d3d12ma_pools(heaps: *mut c_void, most: u32, out: *mut u64);
    fn leonida_d3d12ma_sparse(heaps: *mut c_void, most: u32, sparse: *mut u64, cap: u64, count: *mut u64, room: *mut u64);
    fn leonida_d3d12ma_heap_of(heaps: *mut c_void, texture: *mut c_void) -> u64;
    fn leonida_d3d12ma_relocate(
        heaps: *mut c_void,
        device: *mut c_void,
        old: *mut c_void,
        texture: *mut *mut c_void,
        bytes: *mut u64,
    ) -> HRESULT;
    #[cfg(test)]
    fn leonida_d3d12ma_account_touches(heaps: *mut c_void) -> u64;
    #[cfg(test)]
    fn leonida_d3d12ma_test_heaps_new(account: i32, block: u64) -> *mut c_void;
    #[cfg(test)]
    fn leonida_d3d12ma_test_heaps_free(heaps: *mut c_void);
    #[cfg(test)]
    fn leonida_d3d12ma_test_account_add(heaps: *mut c_void, heap: u64, bytes: u64, pool: i32) -> i32;
    #[cfg(test)]
    fn leonida_d3d12ma_test_account_sub(heaps: *mut c_void, heap: u64, bytes: u64);
}

/// `leonida_d3d12ma_create`'s flags (`d3d12ma/shim.cpp`): the device's
/// allocation info kept by description (`LEONIDA_TEXHEAP_INFO_CACHE`), the
/// heaps' search narrowed to the free lists that fit
/// (`LEONIDA_TEXHEAP_NARROW_SEARCH`). Both from skuza-oss/vodka v0.6.1
/// (`a3afc7a`, work by iPixzl), adapted.
const INFO_CACHE: u32 = 1;
const NARROW_SEARCH: u32 = 2;
/// The account of the bytes each heap holds, which the compaction reads
/// (`crate::mips`, `LEONIDA_TEX_COMPACT`): asked only with it, so that with
/// it off a texture is placed and let go as before it (no account made,
/// locked or read).
const ACCOUNT: u32 = 4;
/// The pools' heaps kept in order, the fullest first (`LEONIDA_TEXHEAP_SORTED`). As
/// released, the allocator mends one pair of its list for each piece given back, and the
/// title's textures come and go faster than that: a texture then goes to the first heap
/// with room of a list out of order, often a nearly empty one, and a move of the
/// compaction's is refused though a fuller heap further on has room. A model of it at the
/// sizes of a run on an 8 GB card gives 239 MB free in the heaps and 88 moves refused in
/// 5 s, near what such runs say (150 to 255, 130 to 230), and 149 MB and 1 in order.
const KEEP_SORTED: u32 = 8;

fn allocator_flags() -> u32 {
    (u32::from(crate::perf_flags::texheap_info_cache()) * INFO_CACHE)
        | (u32::from(crate::perf_flags::texheap_narrow_search()) * NARROW_SEARCH)
        | (u32::from(crate::mips::compaction_on()) * ACCOUNT)
        | (u32::from(crate::perf_flags::texheap_sorted()) * KEEP_SORTED)
}

/// The size of a heap of the pools' by default: textures of up to this are
/// cut from such heaps (the allocator's own default size for its heaps).
pub(crate) const BLOCK: u64 = 64 << 20;

/// The heaps' size for the run: what `LEONIDA_TEXHEAP_BLOCK_MB` (4, 8, 16, 32, 64
/// or 128) names; unset, 32 MB on a card of 2 to 8.5 GiB and [`BLOCK`] on
/// any other (`crate::cardmem::heap_defaults`, which says it in the log).
/// Smaller heaps empty sooner as the title's textures come and go, and an
/// empty heap goes back to the system; a texture larger than a heap has one
/// of its own. Where each texture lies changes, not what it holds. They find a place on a
/// nearly full card too, where a large one is given the PC's memory (`crate::demoted`).
pub(crate) fn block() -> u64 {
    crate::cardmem::heap_defaults().texheap_block_mb << 20
}

/// The allocator and its pools (the shim's `Heaps`), kept for the run.
struct Allocator(*mut c_void);
// SAFETY: D3D12 Memory Allocator's allocator is made for use from any
// thread (its own locks).
unsafe impl Send for Allocator {}
// SAFETY: as above.
unsafe impl Sync for Allocator {}

/// The rest after a failed make of the allocator, doubled at each failure
/// in a row up to [`MAX_RETRY_AFTER_MS`]: a failure that lasts does not
/// make each placement ask the device again.
const RETRY_AFTER_MS: u64 = 1000;
const MAX_RETRY_AFTER_MS: u64 = 60_000;

/// The rest after `failures` failed makes in a row (at least one).
fn retry_delay_ms(failures: u32) -> u64 {
    let shift = failures.saturating_sub(1).min(6);
    RETRY_AFTER_MS.saturating_mul(1 << shift).min(MAX_RETRY_AFTER_MS)
}

/// The allocator, made at the first placement and kept for the run. A make
/// that fails (the factory, the adapter or the allocator refused, a passing
/// state at the start) is not kept: it is tried again after a rest
/// ([`retry_delay_ms`]), counted from the failure. Placements that ask
/// while one makes it wait for that make, as with a plain `OnceLock`.
struct AllocatorCell {
    allocator: OnceLock<Allocator>,
    /// Failed makes in a row; held while a make runs.
    failures: std::sync::Mutex<u32>,
    /// When (`crate::host::now_ms`) the next make may be tried: 0, any time.
    next_try_ms: std::sync::atomic::AtomicU64,
}

impl AllocatorCell {
    const fn new() -> Self {
        Self {
            allocator: OnceLock::new(),
            failures: std::sync::Mutex::new(0),
            next_try_ms: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn get(&self) -> Option<&Allocator> {
        self.allocator.get()
    }

    /// The allocator, made by `make` if it is not there and no rest is
    /// running at `now` (asked again after a failed make, so the rest
    /// runs from the failure).
    fn get_or_make(&self, now: impl Fn() -> u64, make: impl FnOnce() -> Option<Allocator>) -> Option<&Allocator> {
        use std::sync::atomic::Ordering::{Acquire, Release};
        if let Some(allocator) = self.get() {
            return Some(allocator);
        }
        if now() < self.next_try_ms.load(Acquire) {
            return None;
        }
        let mut failures = self.failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Made, or failed again, while this one waited.
        if let Some(allocator) = self.get() {
            return Some(allocator);
        }
        if now() < self.next_try_ms.load(Acquire) {
            return None;
        }
        match make() {
            Some(allocator) => {
                *failures = 0;
                self.next_try_ms.store(0, Release);
                let _ = self.allocator.set(allocator);
                self.get()
            }
            None => {
                *failures = failures.saturating_add(1);
                self.next_try_ms.store(now().saturating_add(retry_delay_ms(*failures)), Release);
                None
            }
        }
    }
}

static ALLOCATOR: AllocatorCell = AllocatorCell::new();

/// Whether the allocator is made: a placement that failed while it was not
/// failed for want of it, and may succeed at a later ask. Its texture is not
/// kept as never made (`crate::texevents::Hosted::texture`), but the detile
/// that missed it still counts it refused and takes its entry out: it is
/// made again only if a slot or a drain asks for it, or it is placed anew.
pub(crate) fn allocator_ready() -> bool {
    ALLOCATOR.get().is_some()
}

fn allocator(host: &crate::host::Host) -> Option<&'static Allocator> {
    ALLOCATOR.get_or_make(crate::host::now_ms, || make_allocator(host))
}

/// A failed make of the allocator was said at the error level, and a
/// make has not succeeded since: the next failures are said at debug.
static MAKE_FAILURE_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn make_allocator(host: &crate::host::Host) -> Option<Allocator> {
    use std::sync::atomic::Ordering::Relaxed;
    // SAFETY: plain queries and object creation; the allocator
    // holds the device and the adapter it is given.
    let made = unsafe {
        (|| -> windows::core::Result<Allocator> {
            let adapter: IDXGIAdapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))?
                .EnumAdapterByLuid(host.device.GetAdapterLuid())?;
            let mut allocator = std::ptr::null_mut();
            leonida_d3d12ma_create(host.device.as_raw(), adapter.as_raw(), block(), allocator_flags(), &mut allocator)
                .ok()?;
            Ok(Allocator(allocator))
        })()
    };
    match made {
        Ok(allocator) => {
            MAKE_FAILURE_SAID.store(false, Relaxed);
            tracing::info!(
                "placed textures: host textures cut from D3D12 Memory Allocator's heaps of {} MB in the \
                 layer's pools, a heap made while the card's budget allows",
                block() >> 20
            );
            Some(allocator)
        }
        Err(e) => {
            if MAKE_FAILURE_SAID.swap(true, Relaxed) {
                tracing::debug!(error = %e, "placed textures: no allocator for their host textures yet: tried again after a rest");
            } else {
                tracing::error!(error = %e, "placed textures: no allocator for their host textures: tried again after a rest, placements fail meanwhile");
            }
            None
        }
    }
}

/// A host texture of `desc` (the host's layout) in `state`, placed in a
/// piece of a heap of the allocator's (module comment: whether one may be
/// made for it), and the bytes of its piece (what the device answered for
/// the description it was placed with). Else why the allocator or the host
/// refuses it, said once; `None`: there is no allocator yet.
#[track_caller]
pub(crate) fn texture(
    host: &crate::host::Host,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Result<(ID3D12Resource, u64), Option<windows::core::Error>> {
    let allocator = allocator(host).ok_or(None)?;
    let start = std::time::Instant::now();
    let mut texture = std::ptr::null_mut();
    let (mut bytes, mut how, mut saved) = (0u64, 0u32, 0u64);
    let grow = crate::cardmem::may_grow(block());
    // (It may make a heap.)
    let noted = crate::stall::in_driver();
    let before = crate::demoted::before(&host.device).zip(self::bytes());
    // SAFETY: the allocator and the device are live; `desc` is a whole
    // description the caller holds; the out pointers are ours.
    let made = unsafe {
        leonida_d3d12ma_texture(
            allocator.0,
            host.device.as_raw(),
            desc,
            state.0,
            grow.into(),
            &mut texture,
            &mut bytes,
            &mut how,
            &mut saved,
        )
    };
    drop(noted);
    if let Some((before, [heaps, _])) = before {
        let grown = self::bytes().map_or(0, |[now, _]| now.saturating_sub(heaps));
        crate::demoted::made(&host.device, Some(before), grown);
    }
    crate::stallcost::add(crate::stallcost::Kind::Place, start.elapsed());
    if made.is_err() || texture.is_null() {
        let error = windows::core::Error::from(if made.is_err() { made } else { windows::Win32::Foundation::E_FAIL });
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                %error,
                bytes,
                "placed textures: a host texture could not be placed in a heap: none is made (said once)"
            );
        });
        return Err(Some(error));
    }
    match how & 3 {
        1 => crate::cardmem::add(crate::cardmem::PAST_TARGET, 1),
        2 => crate::cardmem::add(crate::cardmem::OWN_HEAP, 1),
        _ => {}
    }
    crate::cardmem::add(crate::cardmem::PLACED, 1);
    if how & 4 != 0 {
        crate::cardmem::add(crate::cardmem::PLACED_SMALL, 1);
        crate::cardmem::add(crate::cardmem::PLACED_SMALL_SAVED, saved);
    }
    crate::made::at("texture placed in a heap", bytes);
    // SAFETY: a reference the call gave us.
    Ok((unsafe { ID3D12Resource::from_raw(texture) }, bytes))
}

/// The allocation info answers the cache gave and those it asked the
/// device for (`LEONIDA_TEXHEAP_INFO_CACHE`; 0, 0 without it or before the
/// first texture).
pub(crate) fn info_counts() -> (u64, u64) {
    let Some(allocator) = ALLOCATOR.get() else { return (0, 0) };
    let (mut hits, mut asked) = (0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe { leonida_d3d12ma_info_counts(allocator.0, &mut hits, &mut asked) };
    (hits, asked)
}

/// The bytes of the heaps on the card and, of them, those in pieces taken
/// (the allocator's own counts); `None` before the first texture. A piece
/// given back is free space of its heap, for the next texture: the heap
/// itself goes back to the system only when it is empty, so letting
/// textures go lowers the second figure and, as a rule, not the card's
/// memory in use.
pub(crate) fn bytes() -> Option<[u64; 2]> {
    let allocator = ALLOCATOR.get()?;
    let (mut heaps, mut taken) = (0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe { leonida_d3d12ma_bytes(allocator.0, &mut heaps, &mut taken) };
    Some([heaps, taken])
}

/// The pools, as bits of `leonida_d3d12ma_blocks`' mask: all three, and
/// those of textures that are no targets ([0] and [2]), the only ones the
/// compaction moves textures in (`leonida_d3d12ma_relocate`).
const ALL_POOLS: u32 = 0b111;
const NO_TARGET_POOLS: u32 = 0b101;

/// The heaps of the pools of `mask`: their count, their bytes and the bytes
/// taken in them (the pools' own statistics); `None` before the first
/// texture. A pass over the heaps: for a line or a guard, not a texture.
fn pool_blocks(mask: u32) -> Option<[u64; 3]> {
    let allocator = ALLOCATOR.get()?;
    let (mut count, mut bytes, mut taken) = (0u64, 0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe { leonida_d3d12ma_blocks(allocator.0, mask, &mut count, &mut bytes, &mut taken) };
    Some([count, bytes, taken])
}

/// The pools' heaps, their count and bytes, and the bytes of all the
/// allocator's heaps (the rest are heaps of one texture); `None` before
/// the first texture. A pass over the heaps: for a line, not a frame.
pub(crate) fn blocks() -> Option<[u64; 3]> {
    let [count, pooled, _] = pool_blocks(ALL_POOLS)?;
    let [all, _] = bytes()?;
    Some([count, pooled, all])
}

/// The heaps of the pools the compaction moves textures in (no targets and
/// on 4 KiB, not the targets' pool), for the guarded compaction
/// (`crate::mips`, `LEONIDA_TEX_COMPACT_GUARDED`) and its line: their
/// count, their bytes and the bytes taken in them; `None` before the first
/// texture. [`blocks`]' pass, over those two pools.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), its `block_usage`.
pub(crate) fn pools_held() -> Option<[u64; 3]> {
    pool_blocks(NO_TARGET_POOLS)
}

/// How full a heap is to count as thin, in thousandths of its size: the
/// pools' line ([`pools_line`]) and the heaps the compaction empties
/// (`crate::mips`, [`sparse`]).
pub(crate) const THIN_MILLI: u32 = 500;

/// The heaps the compaction empties hold at most this much, in thousandths of
/// their size: the percentage `LEONIDA_TEX_COMPACT_FILL` says (51 to 90,
/// anything else the half, [`THIN_MILLI`]); unset, [`SMALL_CARD_MILLI`] on a
/// small card (`crate::cardmem::small_host_card`), the half on others. On an
/// RTX 4070 Laptop 8 GB past its target, 24 to 28 heaps of 32 MB stood with 250
/// to 430 MB free among them and passes every frame gave none back: heaps 55 to
/// 70 % full are above the half, and only their emptier neighbours were looked
/// at. A texture still moves only into a heap fuller than its own (`relocate`),
/// so nothing goes back and forth.
fn emptied_milli() -> u32 {
    static MILLI: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MILLI.get_or_init(|| {
        let milli = fill_milli(std::env::var("LEONIDA_TEX_COMPACT_FILL").ok().as_deref(), crate::cardmem::small_host_card);
        if milli != THIN_MILLI {
            tracing::info!(percent = milli / 10, "streamed textures: the compaction empties heaps up to this full (LEONIDA_TEX_COMPACT_FILL)");
        }
        milli
    })
}

/// [`emptied_milli`] on a small card: what was measured on an 8 GB one.
const SMALL_CARD_MILLI: u32 = 700;

fn fill_milli(value: Option<&str>, small_card: impl FnOnce() -> bool) -> u32 {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return if small_card() { SMALL_CARD_MILLI } else { THIN_MILLI };
    };
    value
        .parse::<u32>()
        .ok()
        .filter(|percent| (51..=90).contains(percent))
        .map_or(THIN_MILLI, |percent| percent * 10)
}

/// The pools' heaps, for the budget's line: per pool (no targets, targets,
/// on 4 KiB) its heaps, their bytes, the bytes taken, and the free bytes of
/// the heaps at most half full and how many those are. That free space is
/// what moving the textures out of those heaps could give back. Empty
/// before the first texture, and with the compaction off (the line as
/// before it).
pub(crate) fn pools_line() -> String {
    if !crate::mips::compaction_on() {
        return String::new();
    }
    let Some(allocator) = ALLOCATOR.get() else { return String::new() };
    let mut out = [0u64; 12];
    // SAFETY: the allocator is live for the run; `out` has the twelve
    // numbers the call writes.
    unsafe { leonida_d3d12ma_pools(allocator.0, THIN_MILLI, out.as_mut_ptr()) };
    pools_text(&out)
}

/// [`pools_line`]'s text of the shim's twelve numbers.
fn pools_text(out: &[u64; 12]) -> String {
    let mb = |b: u64| b >> 20;
    let names = ["no targets", "targets", "on 4 KiB"];
    let parts: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let [heaps, bytes, taken, thin] = [out[i * 4], out[i * 4 + 1], out[i * 4 + 2], out[i * 4 + 3]];
            let (count, free) = (thin >> 48, thin & ((1 << 48) - 1));
            format!(
                "{name} {heaps} heaps, {} MB of them taken of {}, {} MB free in the {count} at most half full",
                mb(taken),
                mb(bytes),
                mb(free)
            )
        })
        .collect();
    format!("; the streamed textures' pools: {}", parts.join("; "))
}

/// The heap `texture`'s piece lies in, as a number; 0 for one not placed
/// in a pool's heap here, and for all with the compaction off (nothing
/// asked of the texture).
pub(crate) fn heap_of(texture: &ID3D12Resource) -> u64 {
    if !crate::mips::compaction_on() {
        return 0;
    }
    let Some(allocator) = ALLOCATOR.get() else { return 0 };
    // SAFETY: the allocator and the resource are live; the shim takes no
    // reference it keeps.
    unsafe { leonida_d3d12ma_heap_of(allocator.0, texture.as_raw()) }
}

/// The heaps of the pools of textures that are no targets holding at most
/// [`emptied_milli`] of their size, the emptiest first, at most `cap`, and the
/// free bytes of the other heaps of those pools; `None` before the first
/// texture or with none. A sparse heap is listed only where the other heaps
/// of its own pool have free space, since a texture moves only within its
/// pool (`d3d12ma/shim.cpp`, `leonida_d3d12ma_sparse`).
pub(crate) fn sparse(cap: usize) -> Option<(Vec<u64>, u64)> {
    let allocator = ALLOCATOR.get()?;
    let mut heaps = vec![0u64; cap];
    let (mut count, mut room) = (0u64, 0u64);
    // SAFETY: the allocator is live; `heaps` has `cap` entries.
    unsafe { leonida_d3d12ma_sparse(allocator.0, emptied_milli(), heaps.as_mut_ptr(), cap as u64, &mut count, &mut room) };
    heaps.truncate(count as usize);
    (!heaps.is_empty()).then_some((heaps, room))
}

/// Moves refused since the start: no heap has a hole for the texture; the first that has
/// one is the texture's own or holds no more; else.
static REFUSED: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

pub(crate) fn refused() -> [u64; 3] {
    REFUSED.each_ref().map(|n| n.load(std::sync::atomic::Ordering::Relaxed))
}

/// A host texture like `old` (description, alignment, pool) in the copy
/// destination state, in the free space of a heap fuller than `old`'s, and
/// its bytes; `None` where there is no such room (no heap is made for it), counted
/// by why ([`refused`]).
pub(crate) fn relocate(host: &crate::host::Host, old: &ID3D12Resource) -> Option<(ID3D12Resource, u64)> {
    let allocator = ALLOCATOR.get()?;
    let (mut texture, mut bytes) = (std::ptr::null_mut(), 0u64);
    // SAFETY: the allocator, the device and `old` are live; the out
    // pointers are ours.
    let made = unsafe { leonida_d3d12ma_relocate(allocator.0, host.device.as_raw(), old.as_raw(), &mut texture, &mut bytes) };
    if made.is_err() || texture.is_null() {
        use windows::Win32::Foundation::{E_ABORT, E_OUTOFMEMORY};
        REFUSED[if made == E_OUTOFMEMORY { 0 } else if made == E_ABORT { 1 } else { 2 }]
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return None;
    }
    crate::made::at("texture moved to a fuller heap", bytes);
    // SAFETY: a reference the call gave us.
    Some((unsafe { ID3D12Resource::from_raw(texture) }, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    /// A stand-in allocator: the cell never hands it to the shim.
    fn stand_in() -> Option<Allocator> {
        Some(Allocator(std::ptr::null_mut()))
    }

    #[test]
    fn the_fill_emptied_goes_by_the_card_unless_it_is_said() {
        for unset in [None, Some(""), Some(" ")] {
            assert_eq!(fill_milli(unset, || true), 700, "a small card: {unset:?}");
            assert_eq!(fill_milli(unset, || false), THIN_MILLI, "a large card: {unset:?}");
        }
        for small in [true, false] {
            for off in ["0", "off", "50", "91", "on"] {
                assert_eq!(fill_milli(Some(off), || small), THIN_MILLI, "{off:?}");
            }
            assert_eq!(fill_milli(Some(" 70 "), || small), 700);
            assert_eq!(fill_milli(Some("90"), || small), 900);
        }
    }

    #[test]
    fn the_rest_after_failed_makes_doubles_up_to_a_minute() {
        assert_eq!(retry_delay_ms(1), 1000);
        assert_eq!(retry_delay_ms(2), 2000);
        assert_eq!(retry_delay_ms(3), 4000);
        assert_eq!(retry_delay_ms(7), MAX_RETRY_AFTER_MS);
        assert_eq!(retry_delay_ms(u32::MAX), MAX_RETRY_AFTER_MS);
    }

    #[test]
    fn a_failed_allocator_make_is_tried_again_after_its_rest_and_a_made_one_kept() {
        let cell = AllocatorCell::new();
        let tries = Cell::new(0);
        let now = Cell::new(10);
        let fail = || {
            tries.set(tries.get() + 1);
            None
        };
        let succeed = || {
            tries.set(tries.get() + 1);
            stand_in()
        };
        assert!(cell.get_or_make(|| now.get(), fail).is_none());
        assert_eq!(tries.get(), 1);
        // Resting: not tried.
        now.set(1009);
        assert!(cell.get_or_make(|| now.get(), succeed).is_none());
        assert_eq!(tries.get(), 1);
        // Rested: tried again, failed again, and the rest doubles.
        now.set(1010);
        assert!(cell.get_or_make(|| now.get(), fail).is_none());
        assert_eq!(tries.get(), 2);
        now.set(3009);
        assert!(cell.get_or_make(|| now.get(), succeed).is_none());
        assert_eq!(tries.get(), 2);
        // Made: kept, never made again.
        now.set(3010);
        assert!(cell.get_or_make(|| now.get(), succeed).is_some());
        assert_eq!(tries.get(), 3);
        assert!(cell.get_or_make(|| now.get(), fail).is_some());
        assert_eq!(tries.get(), 3);
        assert!(cell.get().is_some());
    }

    #[test]
    fn the_rest_runs_from_the_failure_not_from_the_start_of_the_make() {
        let cell = AllocatorCell::new();
        let now = Cell::new(0);
        // Starts at 0, fails at 1500.
        let slow_fail = || {
            now.set(1500);
            None
        };
        assert!(cell.get_or_make(|| now.get(), slow_fail).is_none());
        now.set(2499);
        assert!(cell.get_or_make(|| now.get(), stand_in).is_none());
        now.set(2500);
        assert!(cell.get_or_make(|| now.get(), stand_in).is_some());
    }

    #[test]
    fn placements_that_wait_for_a_make_take_its_allocator() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let cell = AllocatorCell::new();
        let tries = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let made = cell.get_or_make(
                        || 0,
                        || {
                            tries.fetch_add(1, Relaxed);
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            stand_in()
                        },
                    );
                    assert!(made.is_some());
                });
            }
        });
        assert_eq!(tries.load(Relaxed), 1);
    }

    /// The cache's key (`d3d12ma/shim.cpp` `info_key`) holds every field
    /// of a description: a description that differs from another in any
    /// one field is another key, so the device's answer for one is never
    /// given for the other.
    #[test]
    fn a_description_differing_in_any_field_is_another_key() {
        let base = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 0,
            Width: 512,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 10,
            Format: DXGI_FORMAT_BC7_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: D3D12_RESOURCE_FLAG_NONE,
        };
        // SAFETY: two whole descriptions of ours.
        let same = |a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC| unsafe { leonida_d3d12ma_info_key_equal(a, b) == 1 };
        assert!(same(&base, &{ base }));
        let changes: [(&str, fn(&mut D3D12_RESOURCE_DESC)); 12] = [
            ("dimension", |d| d.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE3D),
            ("alignment", |d| d.Alignment = 4096),
            ("width", |d| d.Width = 1024),
            ("width high bits", |d| d.Width = 512 | 1 << 40),
            ("height", |d| d.Height = 512),
            ("depth or array size", |d| d.DepthOrArraySize = 6),
            ("levels", |d| d.MipLevels = 9),
            ("format", |d| d.Format = DXGI_FORMAT_BC7_UNORM_SRGB),
            ("samples", |d| d.SampleDesc.Count = 4),
            ("sample quality", |d| d.SampleDesc.Quality = 1),
            ("layout", |d| d.Layout = D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE),
            ("flags", |d| d.Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET),
        ];
        for (field, change) in changes {
            let mut other = base;
            change(&mut other);
            assert!(!same(&base, &other), "{field}");
        }
    }

    /// The cache with no device (`d3d12ma/shim.cpp` `cached_info`, the
    /// device's answers given by the test): a description asked once is
    /// answered from the cache after, a refused answer is not kept (asked
    /// again), and at its cap every answer is let go and keeping starts
    /// again.
    #[test]
    fn the_info_cache_keeps_answers_but_not_refusals_up_to_its_cap() {
        struct Cache(*mut c_void);
        impl Drop for Cache {
            fn drop(&mut self) {
                // SAFETY: the cache `leonida_d3d12ma_test_cache_new` made.
                unsafe { leonida_d3d12ma_test_cache_free(self.0) };
            }
        }
        // SAFETY: plain calls; the cache lives until `Cache` drops.
        let cache = Cache(unsafe { leonida_d3d12ma_test_cache_new() });
        let desc = |width: u64| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: width,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_BC7_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        // Through the cache, the device answering `size`: (whether it was
        // asked, the answer given).
        let get = |d: &D3D12_RESOURCE_DESC, size: u64| {
            let mut out = D3D12_RESOURCE_ALLOCATION_INFO::default();
            // SAFETY: a live cache, a whole description, an out value of ours.
            let asked = unsafe { leonida_d3d12ma_test_cache_get(cache.0, d, size, 65536, &mut out) } == 1;
            (asked, out.SizeInBytes)
        };
        // SAFETY: a live cache.
        let len = || unsafe { leonida_d3d12ma_test_cache_len(cache.0) };

        // Hit: the first answer is kept and given again, not asked again
        // (the device's answer for it now would not be used).
        assert_eq!(get(&desc(512), 1 << 20), (true, 1 << 20));
        assert_eq!(get(&desc(512), 7), (false, 1 << 20));
        assert_eq!(len(), 1);
        // Refused: not kept, asked again; a later answer is kept.
        assert_eq!(get(&desc(1024), u64::MAX), (true, u64::MAX));
        assert_eq!(len(), 1);
        assert_eq!(get(&desc(1024), u64::MAX), (true, u64::MAX));
        assert_eq!(get(&desc(1024), 2 << 20), (true, 2 << 20));
        assert_eq!(get(&desc(1024), 9), (false, 2 << 20));
        assert_eq!(len(), 2);
        // Full: at the cap, the next answer lets every answer go and is
        // kept alone; one kept before is asked again.
        // SAFETY: a plain call.
        let kept = unsafe { leonida_d3d12ma_info_kept() };
        for width in 0..kept - 2 {
            assert!(get(&desc(1 << 20 | width), 4096).0);
        }
        assert_eq!(len(), kept);
        assert_eq!(get(&desc(512), 3 << 20), (false, 1 << 20), "still kept at the cap");
        assert_eq!(get(&desc(1 << 30), 4096), (true, 4096));
        assert_eq!(len(), 1, "every answer let go at the cap, the new one kept");
        assert_eq!(get(&desc(512), 3 << 20), (true, 3 << 20), "asked again after the reset");
        assert_eq!(get(&desc(1 << 30), 5), (false, 4096));
    }

    /// The narrowed search (`LEONIDA_TEXHEAP_NARROW_SEARCH`,
    /// `d3d12ma/D3D12MemAlloc.cpp`) finds what the full search finds: a
    /// seeded sequence of allocations of mixed sizes and alignments and
    /// frees, replayed in a virtual block (D3D12MA's TLSF with no device)
    /// with the narrowing off and on, gives the same offset to every
    /// allocation and the same refusals, for each strategy that reaches
    /// the worst-case search; and the narrowing did shorten searches (the
    /// sequence reaches it).
    #[test]
    fn the_narrowed_search_finds_the_same_offsets() {
        const STEPS: u32 = 20_000;
        // `D3D12MA::ALLOCATION_FLAG_STRATEGY_MIN_MEMORY`, `_MIN_TIME`; none
        // (the placed textures' pools ask with none).
        let strategies = [0u32, 0x10000, 0x20000];
        let replay = |narrow: bool, seed: u64, strategy: u32| {
            let mut out = vec![0u64; STEPS as usize];
            let mut narrowed = 0u64;
            // SAFETY: an out buffer of `STEPS` values and an out value of ours.
            let n = unsafe {
                leonida_d3d12ma_test_replay(i32::from(narrow), seed, strategy, STEPS, out.as_mut_ptr(), STEPS, &mut narrowed)
            };
            out.truncate(n as usize);
            (out, narrowed)
        };
        let mut shortened = 0;
        for strategy in strategies {
            for seed in [1u64, 0x9E37_79B9_7F4A_7C15, 0xDEAD_BEEF] {
                let (full, _) = replay(false, seed, strategy);
                let (narrow, narrowed) = replay(true, seed, strategy);
                assert!(full.len() > 1000, "the sequence allocates");
                let refused = full.iter().filter(|&&o| o == u64::MAX).count();
                assert!(refused > 0 && refused < full.len(), "the sequence fills the block and fits in it");
                let first = full.iter().zip(&narrow).position(|(a, b)| a != b);
                assert_eq!(
                    first,
                    None,
                    "strategy {strategy:#x} seed {seed:#x}: allocation {first:?} differs (full {:?}, narrowed {:?})",
                    first.map(|i| full[i]),
                    first.map(|i| narrow[i]),
                );
                assert_eq!(full.len(), narrow.len());
                shortened += narrowed;
            }
        }
        assert!(shortened > 0, "no search was narrowed: the test does not reach the narrowed path");
    }

    /// A failed lookup of the larger free lists ends the worst-case search of
    /// D3D12MA's TLSF (its list indices start past the last list,
    /// `d3d12ma/D3D12MemAlloc.cpp`): with two holes of the asked size in one
    /// list and nothing free past them, a request neither hole can align is
    /// refused without walking the lists again from the first, and one that
    /// fits takes the hole that fits, for each strategy that reaches it.
    #[test]
    fn a_missed_lookup_ends_the_worst_case_search() {
        // None (the placed textures' pools), `_MIN_MEMORY`, `_MIN_TIME`.
        for strategy in [0u32, 0x10000, 0x20000] {
            let ask = |alignment: u64| {
                let (mut offset, mut walked) = (0u64, 0u64);
                // SAFETY: two out values of ours.
                let hr = unsafe { leonida_d3d12ma_test_two_holes(strategy, alignment, &mut offset, &mut walked) };
                assert!(hr >= 0, "strategy {strategy:#x}: the block was not laid out ({hr:#x})");
                (offset, walked)
            };
            assert_eq!(ask(512), (u64::MAX, 0), "strategy {strategy:#x}: refused with no list walked again");
            assert_eq!(ask(32), (32, 0), "strategy {strategy:#x}: the hole at 32 fits, found before the walk");
        }
    }

    /// The allocator's flags follow the switches: the kept allocation info
    /// and the narrowed search are on by default (`0` turns each off), the
    /// account only with the compaction.
    #[test]
    fn flags_follow_the_switches() {
        let (info, _) = crate::perf_flags::default_on("LEONIDA_TEXHEAP_INFO_CACHE");
        let (narrow, _) = crate::perf_flags::default_on("LEONIDA_TEXHEAP_NARROW_SEARCH");
        assert_eq!(allocator_flags() & INFO_CACHE != 0, info);
        assert_eq!(allocator_flags() & NARROW_SEARCH != 0, narrow);
        assert_eq!(allocator_flags() & ACCOUNT != 0, crate::mips::compaction_on());
        if std::env::var_os("LEONIDA_TEXHEAP_INFO_CACHE").is_none()
            && std::env::var_os("LEONIDA_TEXHEAP_NARROW_SEARCH").is_none()
            && std::env::var_os("LEONIDA_TEXHEAP_SORTED").is_none()
        {
            let default = INFO_CACHE | NARROW_SEARCH | KEEP_SORTED;
            assert_eq!(allocator_flags() & default, default, "on by default");
        }
        if !crate::mips::compaction_on() {
            assert_eq!(pools_line(), "", "the budget's line as before the compaction");
            assert_eq!(crate::mips::compaction_line(), "", "the budget's line as before the compaction");
        }
    }

    /// A `Heaps` of the shim's with no device (`leonida_d3d12ma_test_heaps_new`).
    struct TestHeaps(*mut c_void);
    impl TestHeaps {
        fn new(account: bool) -> TestHeaps {
            // SAFETY: a plain call; freed on drop.
            TestHeaps(unsafe { leonida_d3d12ma_test_heaps_new(i32::from(account), 64 << 20) })
        }
        fn touches(&self) -> u64 {
            // SAFETY: a live `Heaps`.
            unsafe { leonida_d3d12ma_account_touches(self.0) }
        }
        fn add(&self, heap: u64, bytes: u64, pool: i32) -> bool {
            // SAFETY: a live `Heaps`; the heap is a number the account never follows.
            unsafe { leonida_d3d12ma_test_account_add(self.0, heap, bytes, pool) == 1 }
        }
        fn sub(&self, heap: u64, bytes: u64) {
            // SAFETY: as above.
            unsafe { leonida_d3d12ma_test_account_sub(self.0, heap, bytes) }
        }
        fn sparse(&self) -> (Vec<u64>, u64) {
            let mut heaps = vec![0u64; 8];
            let (mut count, mut room) = (0u64, 0u64);
            // SAFETY: a live `Heaps` with no pools (the listing reads only
            // the account); `heaps` has 8 entries.
            unsafe { leonida_d3d12ma_sparse(self.0, THIN_MILLI, heaps.as_mut_ptr(), 8, &mut count, &mut room) };
            heaps.truncate(count as usize);
            (heaps, room)
        }
    }
    impl Drop for TestHeaps {
        fn drop(&mut self) {
            // SAFETY: made by `leonida_d3d12ma_test_heaps_new`.
            unsafe { leonida_d3d12ma_test_heaps_free(self.0) };
        }
    }

    /// With the account off (the compaction off) the shim's account is never
    /// used: no piece counted, no listing, and the heap of a texture and a
    /// relocation are refused before the texture is looked at (a null one
    /// here); its count of uses stays 0. With it on, the same calls count
    /// and list.
    #[test]
    fn without_the_account_nothing_of_it_is_used() {
        let off = TestHeaps::new(false);
        assert!(!off.add(0x1000, 1 << 20, 0));
        off.sub(0x1000, 1 << 20);
        assert_eq!(off.sparse(), (vec![], 0));
        // SAFETY: the shim returns before it reads the texture (off).
        assert_eq!(unsafe { leonida_d3d12ma_heap_of(off.0, std::ptr::null_mut()) }, 0);
        let (mut texture, mut bytes) = (std::ptr::null_mut(), 0u64);
        // SAFETY: as above: refused before the device or texture is read.
        let relocated = unsafe {
            leonida_d3d12ma_relocate(off.0, std::ptr::null_mut(), std::ptr::null_mut(), &mut texture, &mut bytes)
        };
        assert!(relocated.is_err() && texture.is_null() && bytes == 0);
        assert_eq!(off.touches(), 0, "the account was used with it off");

        let on = TestHeaps::new(true);
        // Two heaps of 64 MB: one a quarter full (sparse), one three
        // quarters (room 16 MB).
        assert!(on.add(0x1000, 16 << 20, 0));
        assert!(on.add(0x2000, 48 << 20, 0));
        assert!(!on.add(0x3000, 1 << 20, -1), "a heap of its own is not counted");
        assert_eq!(on.sparse(), (vec![0x1000], 16 << 20));
        on.sub(0x1000, 16 << 20);
        assert_eq!(on.sparse(), (vec![], 0), "an empty heap leaves the account (and no pool is listed)");
        assert!(on.touches() >= 5);
    }

    /// A texture moves only within its own pool (`relocate`): a sparse heap
    /// whose pool has no free space in its other heaps is not listed, even
    /// where the other pool has some, and the room is its own pool's only.
    /// Adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.
    #[test]
    fn a_sparse_heap_is_listed_only_where_its_own_pool_has_room() {
        let on = TestHeaps::new(true);
        // Pool 0: one heap a quarter full, none fuller. Pool 2: one heap
        // three quarters full (16 MB free).
        assert!(on.add(0x1000, 16 << 20, 0));
        assert!(on.add(0x2000, 48 << 20, 2));
        assert_eq!(on.sparse(), (vec![], 0), "pool 2's free space is no room for pool 0's textures");
        // A fuller heap in pool 0 (8 MB free): pool 0's sparse heap is listed
        // with that room only.
        assert!(on.add(0x3000, 56 << 20, 0));
        assert_eq!(on.sparse(), (vec![0x1000], 8 << 20));
        // A sparse heap of pool 2 too: both listed, the emptiest first, with
        // both pools' room.
        assert!(on.add(0x4000, 4 << 20, 2));
        assert_eq!(on.sparse(), (vec![0x4000, 0x1000], 24 << 20));
    }

    /// On a device (WARP or the card): an allocator made without the
    /// account places and lets go textures with no use of it and says no
    /// heap for them; made with it, it counts them.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn a_device_allocator_without_the_account_never_uses_it() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain creation calls; out pointers are ours; every
        // object made is let go before the allocator.
        unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).expect("device");
            let device = device.expect("device");
            let adapter: IDXGIAdapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                .expect("factory")
                .EnumAdapterByLuid(device.GetAdapterLuid())
                .expect("adapter");
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: 256,
                Height: 256,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            for account in [false, true] {
                let mut heaps = std::ptr::null_mut();
                leonida_d3d12ma_create(
                    device.as_raw(),
                    adapter.as_raw(),
                    BLOCK,
                    if account { ACCOUNT } else { 0 },
                    &mut heaps,
                )
                .ok()
                .expect("allocator");
                let mut textures = Vec::new();
                for _ in 0..4 {
                    let (mut texture, mut bytes, mut how, mut saved) = (std::ptr::null_mut(), 0u64, 0u32, 0u64);
                    leonida_d3d12ma_texture(
                        heaps,
                        device.as_raw(),
                        &desc,
                        D3D12_RESOURCE_STATE_COMMON.0,
                        1,
                        &mut texture,
                        &mut bytes,
                        &mut how,
                        &mut saved,
                    )
                    .ok()
                    .expect("texture");
                    textures.push(ID3D12Resource::from_raw(texture));
                }
                let heap = leonida_d3d12ma_heap_of(heaps, textures[0].as_raw());
                drop(textures);
                let touches = leonida_d3d12ma_account_touches(heaps);
                if account {
                    assert_ne!(heap, 0);
                    assert!(touches >= 9, "4 counted, 1 asked, 4 let go: {touches}");
                } else {
                    assert_eq!(heap, 0);
                    assert_eq!(touches, 0);
                }
                // The allocator is kept for the run in the layer: none is let
                // go here either (the shim has no call for it).
            }
        }
    }

    /// Textures of the title's sizes, an eighth of them, come and go in heaps of 4 MB while the compaction moves
    /// them as in play: with the heaps kept in order, less stands free in them, fewer moves are refused and fewer
    /// are made. On the allocator itself, with 130 MB of textures.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn heaps_kept_in_order_hold_less_for_nothing() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        const PAGE: u64 = 64 << 10;
        const HEAP: u64 = 4 << 20;
        // Pages of a texture, and how often: of the bytes, a third in the largest, a third in the next.
        const SIZES: [(u32, u64); 5] = [(43, 7), (11, 32), (3, 67), (2, 50), (1, 100)];
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain creation calls; out pointers are ours.
        let (device, adapter) = unsafe {
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).expect("device");
            let device = device.expect("device");
            let adapter: IDXGIAdapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                .expect("factory")
                .EnumAdapterByLuid(device.GetAdapterLuid())
                .expect("adapter");
            (device, adapter)
        };
        let desc = |pages: u32| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 128,
            Height: 128 * pages,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        // Free MB on average, moves refused, moves made.
        let run = |sorted: bool| {
            let mut heaps = std::ptr::null_mut();
            let flags = ACCOUNT | INFO_CACHE | if sorted { KEEP_SORTED } else { 0 };
            // SAFETY: the device and the adapter are live; the allocator is kept, as the layer's.
            unsafe { leonida_d3d12ma_create(device.as_raw(), adapter.as_raw(), HEAP, flags, &mut heaps) }.ok().expect("allocator");
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = move |below: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed % below
            };
            let place = |pages: u32| {
                let (mut texture, mut bytes, mut how, mut saved) = (std::ptr::null_mut(), 0u64, 0u32, 0u64);
                // SAFETY: live objects, out values of ours, a texture that is ours then.
                unsafe {
                    leonida_d3d12ma_texture(heaps, device.as_raw(), &desc(pages), 0, 1, &mut texture, &mut bytes, &mut how, &mut saved)
                        .ok()
                        .expect("texture");
                    assert_eq!((bytes, how), (u64::from(pages) * PAGE, 0));
                    (ID3D12Resource::from_raw(texture), pages)
                }
            };
            let mut size = || {
                let mut n = random(SIZES.iter().map(|s| s.1).sum());
                SIZES.iter().find(|s| if n < s.1 { true } else { n -= s.1; false }).expect("a size").0
            };
            let most = (130 << 20) / PAGE;
            let (mut all, mut shown) = (0u64, Vec::new());
            let (mut free, mut refused, mut moved) = (0, 0u32, 0u32);
            for frame in 0..1_500u64 {
                while all < most {
                    let pages = size();
                    all += u64::from(pages);
                    shown.push(place(pages));
                }
                let mut out = 0;
                while out < most / 100 {
                    let (texture, pages) = shown.swap_remove((frame * 7_919 + out * 31) as usize % shown.len());
                    drop(texture);
                    (all, out) = (all - u64::from(pages), out + u64::from(pages));
                }
                let mut sparse = [0u64; 64];
                let (mut count, mut room, mut tries) = (0u64, 0u64, 4);
                // SAFETY: the allocator is live; `sparse` has its 64 entries.
                unsafe { leonida_d3d12ma_sparse(heaps, SMALL_CARD_MILLI, sparse.as_mut_ptr(), 64, &mut count, &mut room) };
                for (texture, _) in shown.iter_mut() {
                    // SAFETY: live objects, out values of ours, a texture that is ours then.
                    unsafe {
                        if tries == 0 || !sparse[..count as usize].contains(&leonida_d3d12ma_heap_of(heaps, texture.as_raw())) {
                            continue;
                        }
                        let (mut into, mut bytes) = (std::ptr::null_mut(), 0u64);
                        if leonida_d3d12ma_relocate(heaps, device.as_raw(), texture.as_raw(), &mut into, &mut bytes).is_ok() {
                            *texture = ID3D12Resource::from_raw(into);
                            moved += 1;
                        } else {
                            (refused, tries) = (refused + 1, tries - 1);
                        }
                    }
                }
                let (mut n, mut bytes, mut taken) = (0u64, 0u64, 0u64);
                // SAFETY: as above.
                unsafe { leonida_d3d12ma_blocks(heaps, 1, &mut n, &mut bytes, &mut taken) };
                free += (bytes - taken) >> 10;
            }
            (free / 1_500, refused, moved)
        };
        let [before, sorted] = [false, true].map(run);
        println!("KB free in heaps of 4 MB for 130 MB of textures, moves refused, moves made: one swap {before:?}, in order {sorted:?}");
        assert!(sorted.0 < before.0 && sorted.1 <= before.1, "{before:?} {sorted:?}");
    }

    /// The guarded compaction reads the pools it moves textures in: no
    /// targets ([0]) and on 4 KiB ([2]), not the targets' ([1]); the
    /// budget's line reads all three.
    #[test]
    fn the_guard_reads_only_the_pools_the_compaction_moves_in() {
        assert_eq!(NO_TARGET_POOLS, 1 << 0 | 1 << 2);
        assert_eq!(ALL_POOLS, NO_TARGET_POOLS | 1 << 1);
    }

    /// The size a card other than a small one keeps (`crate::cardmem`'s
    /// `heap_defaults_tests` for the choice).
    #[test]
    fn the_heaps_are_64_mb_by_default() {
        assert_eq!(BLOCK, 64 << 20);
    }

    #[test]
    fn the_pools_line_names_the_thin_heaps_and_their_free_space() {
        let mut out = [0u64; 12];
        // No targets: 21 heaps of 64 MB, 440 MB taken, 12 heaps at most half
        // full with 600 MB free.
        out[..4].copy_from_slice(&[21, 21 * (64 << 20), 440 << 20, 12 << 48 | 600 << 20]);
        let text = pools_text(&out);
        assert!(text.contains("no targets 21 heaps, 440 MB of them taken of 1344, 600 MB free in the 12 at most half full"), "{text}");
        assert!(text.contains("targets 0 heaps"), "{text}");
        assert!(text.contains("on 4 KiB 0 heaps"), "{text}");
    }
}
