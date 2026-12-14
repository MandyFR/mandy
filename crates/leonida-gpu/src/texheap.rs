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
    fn leonida_d3d12ma_blocks(heaps: *mut c_void, count: *mut u64, bytes: *mut u64);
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

fn allocator_flags() -> u32 {
    (u32::from(crate::perf_flags::texheap_info_cache()) * INFO_CACHE)
        | (u32::from(crate::perf_flags::texheap_narrow_search()) * NARROW_SEARCH)
        | (u32::from(crate::mips::compaction_on()) * ACCOUNT)
}

/// The size of a heap of the pools' by default: textures of up to this are
/// cut from such heaps (the allocator's own default size for its heaps).
pub(crate) const BLOCK: u64 = 64 << 20;

/// The heaps' size for the run: [`BLOCK`], or what
/// `LEONIDA_TEXHEAP_BLOCK_MB` (16, 32, 64 or 128) names. Smaller heaps empty
/// sooner as the title's textures come and go, and an empty heap goes back
/// to the system; a texture larger than a heap has one of its own. Where
/// each texture lies changes, not what it holds.
pub(crate) fn block() -> u64 {
    static SIZE: OnceLock<u64> = OnceLock::new();
    *SIZE.get_or_init(|| {
        let asked = leonida_core::switch::word("LEONIDA_TEXHEAP_BLOCK_MB", &["16", "32", "64", "128"]);
        let size = block_of(asked);
        if asked.is_some() {
            tracing::info!(mb = size >> 20, "placed textures: heaps of this size (LEONIDA_TEXHEAP_BLOCK_MB)");
        }
        size
    })
}

/// The heaps' size a word of `LEONIDA_TEXHEAP_BLOCK_MB` names ([`block`]).
fn block_of(asked: Option<&str>) -> u64 {
    asked.and_then(|w| w.parse::<u64>().ok()).map_or(BLOCK, |mb| mb << 20)
}

/// The allocator and its pools (the shim's `Heaps`), kept for the run.
struct Allocator(*mut c_void);
// SAFETY: D3D12 Memory Allocator's allocator is made for use from any
// thread (its own locks).
unsafe impl Send for Allocator {}
// SAFETY: as above.
unsafe impl Sync for Allocator {}

static ALLOCATOR: OnceLock<Option<Allocator>> = OnceLock::new();

fn allocator(host: &crate::host::Host) -> Option<&'static Allocator> {
    ALLOCATOR
        .get_or_init(|| {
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
                    tracing::info!(
                        "placed textures: host textures cut from D3D12 Memory Allocator's heaps of {} MB in the \
                         layer's pools, a heap made while the card's budget allows",
                        block() >> 20
                    );
                    Some(allocator)
                }
                Err(e) => {
                    tracing::error!(error = %e, "placed textures: no allocator for their host textures: none is made");
                    None
                }
            }
        })
        .as_ref()
}

/// A host texture of `desc` (the host's layout) in `state`, placed in a
/// piece of a heap of the allocator's (module comment: whether one may be
/// made for it), and the bytes of its piece (what the device answered for
/// the description it was placed with). `None`, said once, if the
/// allocator or the host refuses it.
#[track_caller]
pub(crate) fn texture(
    host: &crate::host::Host,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<(ID3D12Resource, u64)> {
    let allocator = allocator(host)?;
    let start = std::time::Instant::now();
    let mut texture = std::ptr::null_mut();
    let (mut bytes, mut how, mut saved) = (0u64, 0u32, 0u64);
    let grow = crate::cardmem::may_grow(block());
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
    crate::stallcost::add(crate::stallcost::Kind::Place, start.elapsed());
    if made.is_err() || texture.is_null() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                error = %windows::core::Error::from(made),
                bytes,
                "placed textures: a host texture could not be placed in a heap: none is made (said once)"
            );
        });
        return None;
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
    Some((unsafe { ID3D12Resource::from_raw(texture) }, bytes))
}

/// The allocation info answers the cache gave and those it asked the
/// device for (`LEONIDA_TEXHEAP_INFO_CACHE`; 0, 0 without it or before the
/// first texture).
pub(crate) fn info_counts() -> (u64, u64) {
    let Some(allocator) = ALLOCATOR.get().and_then(Option::as_ref) else { return (0, 0) };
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
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut heaps, mut taken) = (0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe { leonida_d3d12ma_bytes(allocator.0, &mut heaps, &mut taken) };
    Some([heaps, taken])
}

/// The pools' heaps, their count and bytes, and the bytes of all the
/// allocator's heaps (the rest are heaps of one texture); `None` before
/// the first texture. A pass over the heaps: for a line, not a frame.
pub(crate) fn blocks() -> Option<[u64; 3]> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut count, mut pooled, mut all, mut taken) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe {
        leonida_d3d12ma_blocks(allocator.0, &mut count, &mut pooled);
        leonida_d3d12ma_bytes(allocator.0, &mut all, &mut taken);
    }
    Some([count, pooled, all])
}

/// The pools' heaps for the guarded compaction (`crate::mips`,
/// `LEONIDA_TEX_COMPACT_GUARDED`): their count, their bytes and the bytes
/// taken in them, the heaps of one texture counted as taken whole (the
/// allocator's counts are of all its heaps); `None` before the first
/// texture. Two passes over the pools' statistics, no lock of the account.
/// Adapted from skuza-oss/vodka 0585b40 (GPL-3.0-or-later), its `block_usage`.
pub(crate) fn pools_held() -> Option<[u64; 3]> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut count, mut pooled, mut all, mut taken) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: the allocator is live for the run; the out pointers are ours.
    unsafe {
        leonida_d3d12ma_blocks(allocator.0, &mut count, &mut pooled);
        leonida_d3d12ma_bytes(allocator.0, &mut all, &mut taken);
    }
    Some([count, pooled, pooled_taken(pooled, all, taken)])
}

/// The bytes taken in the pools' heaps of the allocator's counts: all its
/// pieces less the heaps of one texture (`all` less `pooled`), at most the
/// pools' bytes.
fn pooled_taken(pooled: u64, all: u64, taken: u64) -> u64 {
    taken.saturating_sub(all.saturating_sub(pooled)).min(pooled)
}

/// How full a heap is to count as thin, in thousandths of its size: the
/// pools' line ([`pools_line`]) and the heaps the compaction empties
/// (`crate::mips`, [`sparse`]).
pub(crate) const THIN_MILLI: u32 = 500;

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
    let Some(allocator) = ALLOCATOR.get().and_then(Option::as_ref) else { return String::new() };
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
    let Some(allocator) = ALLOCATOR.get().and_then(Option::as_ref) else { return 0 };
    // SAFETY: the allocator and the resource are live; the shim takes no
    // reference it keeps.
    unsafe { leonida_d3d12ma_heap_of(allocator.0, texture.as_raw()) }
}

/// The heaps of the pools of textures that are no targets holding at most
/// [`THIN_MILLI`] of their size, the emptiest first, at most `cap`, and the
/// free bytes of the other heaps of those pools; `None` before the first
/// texture or with none. A sparse heap is listed only where the other heaps
/// of its own pool have free space, since a texture moves only within its
/// pool (`d3d12ma/shim.cpp`, `leonida_d3d12ma_sparse`).
pub(crate) fn sparse(cap: usize) -> Option<(Vec<u64>, u64)> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let mut heaps = vec![0u64; cap];
    let (mut count, mut room) = (0u64, 0u64);
    // SAFETY: the allocator is live; `heaps` has `cap` entries.
    unsafe { leonida_d3d12ma_sparse(allocator.0, THIN_MILLI, heaps.as_mut_ptr(), cap as u64, &mut count, &mut room) };
    heaps.truncate(count as usize);
    (!heaps.is_empty()).then_some((heaps, room))
}

/// A host texture like `old` (description, alignment, pool) in the copy
/// destination state, in the free space of a heap fuller than `old`'s, and
/// its bytes; `None` where there is no such room (no heap is made for it).
pub(crate) fn relocate(host: &crate::host::Host, old: &ID3D12Resource) -> Option<(ID3D12Resource, u64)> {
    let allocator = ALLOCATOR.get()?.as_ref()?;
    let (mut texture, mut bytes) = (std::ptr::null_mut(), 0u64);
    // SAFETY: the allocator, the device and `old` are live; the out
    // pointers are ours.
    let made = unsafe { leonida_d3d12ma_relocate(allocator.0, host.device.as_raw(), old.as_raw(), &mut texture, &mut bytes) };
    if made.is_err() || texture.is_null() {
        return None;
    }
    crate::made::at("texture moved to a fuller heap", bytes);
    // SAFETY: a reference the call gave us.
    Some((unsafe { ID3D12Resource::from_raw(texture) }, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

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
        {
            assert_eq!(allocator_flags() & (INFO_CACHE | NARROW_SEARCH), INFO_CACHE | NARROW_SEARCH, "on by default");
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

    /// The pools' taken bytes: the allocator's pieces less its heaps of one
    /// texture, never past the pools' bytes nor under 0.
    #[test]
    fn the_pools_taken_bytes_leave_out_the_heaps_of_one_texture() {
        let mb = |n: u64| n << 20;
        // 21 heaps of 64 MB (1344 MB) and 300 MB of heaps of one texture;
        // 776 MB of pieces in all: 476 MB in the pools.
        assert_eq!(pooled_taken(mb(1344), mb(1644), mb(776)), mb(476));
        assert_eq!(pooled_taken(mb(1344), mb(1344), mb(476)), mb(476), "no heap of one texture");
        assert_eq!(pooled_taken(mb(1344), mb(1644), mb(100)), 0, "never under 0");
        assert_eq!(pooled_taken(mb(64), mb(64), mb(128)), mb(64), "never past the pools");
    }

    #[test]
    fn the_heaps_are_64_mb_unless_asked_otherwise() {
        assert_eq!(block_of(None), BLOCK);
        assert_eq!(BLOCK, 64 << 20);
        assert_eq!(block_of(Some("16")), 16 << 20);
        assert_eq!(block_of(Some("32")), 32 << 20);
        assert_eq!(block_of(Some("128")), 128 << 20);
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
