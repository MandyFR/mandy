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

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DESC, D3D12_RESOURCE_STATES, ID3D12Heap, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
use windows::core::{GUID, HRESULT, Interface};

#[cfg(d3d12ma)]
unsafe extern "C" {
    fn d3d12ma_create(device: *mut c_void, adapter: *mut c_void, block: u64, heaps: *mut *mut c_void) -> HRESULT;
    fn d3d12ma_texture(
        heaps: *mut c_void,
        device: *mut c_void,
        desc: *const D3D12_RESOURCE_DESC,
        state: i32,
        grow: i32,
        texture: *mut *mut c_void,
        heap: *mut *mut c_void,
        bytes: *mut u64,
        how: *mut u32,
        saved: *mut u64,
    ) -> HRESULT;
    fn d3d12ma_bytes(heaps: *mut c_void, all: *mut u64, taken: *mut u64);
    fn d3d12ma_blocks(heaps: *mut c_void, count: *mut u64, bytes: *mut u64);
}

/// The allocator's four entry points in a build without it (`build.rs` found no C++ compiler: no `cfg(d3d12ma)`).
/// Its making is refused, so [`allocator`] keeps none: no texture is placed in a heap ([`texture`] answers `None`)
/// and [`bytes`] and [`blocks`] answer `None`; the other three are never reached.
#[cfg(not(d3d12ma))]
mod absent {
    use windows::Win32::Foundation::E_NOTIMPL;

    use super::{D3D12_RESOURCE_DESC, HRESULT, c_void};

    pub(super) unsafe fn d3d12ma_create(_: *mut c_void, _: *mut c_void, _: u64, _: *mut *mut c_void) -> HRESULT {
        E_NOTIMPL
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn d3d12ma_texture(
        _: *mut c_void,
        _: *mut c_void,
        _: *const D3D12_RESOURCE_DESC,
        _: i32,
        _: i32,
        _: *mut *mut c_void,
        _: *mut *mut c_void,
        _: *mut u64,
        _: *mut u32,
        _: *mut u64,
    ) -> HRESULT {
        E_NOTIMPL
    }

    pub(super) unsafe fn d3d12ma_bytes(_: *mut c_void, _: *mut u64, _: *mut u64) {}

    pub(super) unsafe fn d3d12ma_blocks(_: *mut c_void, _: *mut u64, _: *mut u64) {}
}
#[cfg(not(d3d12ma))]
use absent::{d3d12ma_blocks, d3d12ma_bytes, d3d12ma_create, d3d12ma_texture};

/// The size of a heap of the pools': textures of up to this are cut from
/// such heaps (the allocator's own default size for its heaps).
pub(crate) const BLOCK: u64 = 64 << 20;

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
                    d3d12ma_create(host.device.as_raw(), adapter.as_raw(), BLOCK, &mut allocator).ok()?;
                    Ok(Allocator(allocator))
                })()
            };
            match made {
                Ok(allocator) => {
                    tracing::info!(
                        "placed textures: host textures cut from D3D12 Memory Allocator's heaps of {} MB in the \
                         layer's pools, a heap made while the card's budget allows",
                        BLOCK >> 20
                    );
                    Some(allocator)
                }
                Err(e) => {
                    if cfg!(d3d12ma) {
                        tracing::warn!(error = %e, "{}", no_allocator_line(true));
                    } else {
                        tracing::info!("{}", no_allocator_line(false));
                    }
                    None
                }
            }
        })
        .as_ref()
}

/// What is said where there is no allocator, `built` with it or not: the placed textures are then made as the
/// title's own are (`crate::resource::placed_host_texture`; ours, the model's build has the allocator always).
fn no_allocator_line(built: bool) -> &'static str {
    if built {
        "placed textures: the host refused the texture heap's allocator: their host textures are made as the title's \
         own textures are"
    } else {
        "placed textures: this build has no allocator for the texture heap (no C++ compiler at its build): their host \
         textures are made as the title's own textures are"
    }
}

/// Whether the allocator is there for [`texture`] (made at the first ask):
/// not in a build without it, nor where the host refused its making.
pub(crate) fn present(host: &crate::host::Host) -> bool {
    allocator(host).is_some()
}

/// A host texture of `desc` (the host's layout) in `state`, placed in a
/// piece of a heap of the allocator's (module comment: whether one may be
/// made for it). `None`, said once, if the allocator or the host refuses
/// it; `None` too where the heap it is in could not be waited for until it
/// is mapped ([`mapped_once`]).
#[track_caller]
pub(crate) fn texture(
    host: &crate::host::Host,
    desc: *const D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Option<ID3D12Resource> {
    let allocator = allocator(host)?;
    let (mut texture, mut heap) = (std::ptr::null_mut(), std::ptr::null_mut());
    let (mut bytes, mut how, mut saved) = (0u64, 0u32, 0u64);
    let grow = crate::cardmem::may_grow(BLOCK);
    // SAFETY: the allocator and the device are live; `desc` is a whole
    // description the caller holds; the out pointers are ours.
    let made = unsafe {
        d3d12ma_texture(
            allocator.0,
            host.device.as_raw(),
            desc,
            state.0,
            grow.into(),
            &mut texture,
            &mut heap,
            &mut bytes,
            &mut how,
            &mut saved,
        )
    };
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
    // SAFETY: a reference the call gave us.
    let texture = unsafe { ID3D12Resource::from_raw(texture) };
    // The shim gives the heap with every texture; without one, the texture is let go.
    if heap.is_null() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                "placed textures: the allocator gave a host texture without its heap: it is not made (said once)"
            );
        });
        return None;
    }
    // SAFETY: the heap the texture is in, with a reference for us to release.
    let heap = unsafe { ID3D12Heap::from_raw(heap) };
    // A texture is counted once it is handed out: one whose heap's wait failed is let go first.
    if let Err(e) = mapped_once(host, &heap) {
        // Its first line, then every power-of-two-th: a wait that cannot be made fails for every placement.
        static NOT_MAPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NOT_MAPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::warn!(
                error = %e,
                times = n,
                "placed textures: a heap of host textures is not mapped: its texture is not made (the first time, then \
                 at each power of two)"
            );
        }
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
    Some(texture)
}

/// Ours' mark on a heap waited for until it is mapped ([`mapped_once`]): its private data.
const MAPPED_MARK: GUID = GUID::from_u128(0x5f1d_8a3e_c24b_4b97_a0e6_7c3b_91d2_4e58);

/// Ours, not the model's: a texture is handed out only once the heap it is in is mapped into the card's address
/// space (`crate::host::mapped`; `LEONIDA_WAIT_RESIDENT=0`: not), as ours' blocks and committed textures are. Lists
/// sent before a heap is made read our view heaps as they are: a slot made with a texture in the new heap is a page
/// fault for them until the heap is mapped (`crate::host` `wait_resident`: the device losses of 2026-11-25).
///
/// Each heap is waited for once, at the first placement in it that finds it without ours' mark, and marked after
/// the wait. So the decision is the heap's own: a texture another thread places in a new heap before its maker has
/// waited finds no mark and waits itself, and a heap given back and another made at its address is a new object
/// with no mark. (A count of the heaps' bytes across a making, the first way of this, missed both: the bytes had
/// grown already for the other thread, and a heap given back meanwhile hid the growth.) The wait is a copy sent to a
/// queue after the heap was made, so it covers the heap whichever placement waits.
fn mapped_once(host: &crate::host::Host, heap: &ID3D12Heap) -> windows::core::Result<()> {
    if marked(heap) {
        return Ok(());
    }
    crate::host::mapped(&host.device)?;
    let mark = 1u8;
    // SAFETY: one byte of ours, which the host copies.
    unsafe { heap.SetPrivateData(&MAPPED_MARK, 1, Some((&raw const mark).cast())) }
}

/// Whether `heap` has ours' mark ([`mapped_once`]).
fn marked(heap: &ID3D12Heap) -> bool {
    let mut size = 0u32;
    // SAFETY: a size query on a live object; no data is asked for.
    unsafe { heap.GetPrivateData(&MAPPED_MARK, &mut size, None) }.is_ok() && size > 0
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
    unsafe { d3d12ma_bytes(allocator.0, &mut heaps, &mut taken) };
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
        d3d12ma_blocks(allocator.0, &mut count, &mut pooled);
        d3d12ma_bytes(allocator.0, &mut all, &mut taken);
    }
    Some([count, pooled, all])
}

#[cfg(test)]
mod tests {
    use super::{mapped_once, marked, no_allocator_line};
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT,
        ID3D12Heap,
    };

    /// A heap of 64 KiB of the card's memory, made by the test.
    fn heap(host: &crate::host::Host) -> ID3D12Heap {
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: 64 << 10,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES,
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        unsafe { host.device.CreateHeap(&desc, &mut heap) }.expect("a heap");
        heap.expect("a heap")
    }

    /// Each heap a texture is placed in is waited for until it is mapped,
    /// once (`crate::host::mapped`): the first placement in it asks, the
    /// next ones do not, and a heap made later asks again, whatever address
    /// it has (the mark is the heap's own private data).
    #[test]
    fn a_heap_is_waited_for_once_until_it_is_mapped() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU here
        };
        println!("the host card's vendor: {:x?}", crate::host::host_card_vendor());
        let asked = || crate::host::MAPPED_ASKED.get();
        let first = heap(host);
        let before = asked();
        mapped_once(host, &first).expect("waited");
        assert_eq!(asked() - before, 1, "a heap nothing was placed in yet is waited for");
        mapped_once(host, &first).expect("waited");
        mapped_once(host, &first).expect("waited");
        assert_eq!(asked() - before, 1, "a heap waited for once is not waited for again");
        drop(first);
        let second = heap(host);
        mapped_once(host, &second).expect("waited");
        assert_eq!(asked() - before, 2, "a heap made after is waited for, at whatever address");
    }

    /// A heap is marked only once its wait returned: one whose wait failed
    /// has no mark, and the next placement in it waits again.
    #[test]
    fn a_heap_whose_wait_failed_is_not_marked_and_is_waited_for_again() {
        let Some(host) = crate::host::host() else {
            return; // no host GPU here
        };
        println!("the host card's vendor: {:x?}", crate::host::host_card_vendor());
        let asked = || crate::host::MAPPED_ASKED.get();
        let heap = heap(host);
        crate::host::MAPPED_FAILS.set(true);
        let failed = mapped_once(host, &heap);
        let marked_after_the_failure = marked(&heap);
        crate::host::MAPPED_FAILS.set(false);
        assert!(failed.is_err(), "the failed wait is told");
        assert!(!marked_after_the_failure, "a heap whose wait failed is not marked");
        let before = asked();
        mapped_once(host, &heap).expect("waited");
        assert_eq!(asked() - before, 1, "the next placement in it waits again");
        assert!(marked(&heap), "and marks it once its wait returned");
    }

    /// Without the allocator the placed textures are still made, as the
    /// title's own are (`crate::resource::placed_host_texture`): the line
    /// says so, for a build without it and for a host that refused it.
    #[test]
    fn the_line_without_an_allocator_says_the_textures_are_made_as_before() {
        for built in [false, true] {
            let line = no_allocator_line(built);
            assert!(line.contains("made as the title's own textures are"), "{line}");
            assert!(!line.contains("none is made"), "{line}");
        }
        assert!(no_allocator_line(false).contains("this build has no allocator"));
        assert!(no_allocator_line(true).contains("the host refused"));
    }
}
