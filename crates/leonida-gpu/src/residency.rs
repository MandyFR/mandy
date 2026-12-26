//! WDDM video-memory residency priorities (`ID3D12Device1::SetResidencyPriority`).
//!
//! What Windows ranks by itself (Microsoft's "Residency" page, "Default priority
//! algorithm"): what is created with the flag of a render target, a depth buffer or
//! unordered access gets `HIGH`, plus its size in steps of 10 MB in the low 16 bits;
//! everything else, a heap of buffers too, `NORMAL`. On 6–12 GiB GPUs under memory pressure,
//! WDDM's video memory manager (`VidMm`) treats render targets, depth-stencil
//! buffers, frame-generation surfaces, and GPU work heaps the same as cold
//! streamed textures or system-memory staging buffers, causing eviction stalls
//! when hot frame resources are paged out across PCIe.
//!
//! This module assigns a four-tier priority hierarchy strictly within D3D12's
//! guaranteed non-privileged range (`LOW`..=`HIGH`; `MAXIMUM` is avoided per
//! Microsoft's D3D12 guidance because it is not guaranteed on all systems):
//!
//! - [`Priority::Critical`] (`D3D12_RESIDENCY_PRIORITY_HIGH`, `0xA001_0000`):
//!   committed render targets, depth-stencil textures and depth twins, frame
//!   generation and sharpening surfaces, card-local buffer heaps (`heaps::Kind::Card`),
//!   and the shared alias pool's heaps on cards under 10 GiB ([`alias_pool`]).
//! - [`Priority::Elevated`] (`0x9000_0000`, midpoint between `NORMAL` and `HIGH`):
//!   committed unordered-access textures, shader-writable card buffers, and
//!   CPU-visible VRAM (`GPU_UPLOAD` / NVAPI CVV) allocations.
//! - *(Untouched WDDM default `NORMAL`, `0x7800_0000`)*: read-only streamed and
//!   sampled textures, so WDDM trims cold streamed textures before hot targets.
//! - [`Priority::Low`] (`D3D12_RESIDENCY_PRIORITY_LOW`, `0x5000_0000`):
//!   system-memory upload, read-back, and shared staging heaps/buffers, and
//!   the heaps of an alias pool the title has placed anew since (`crate::poolheap`).
//!
//! Note: D3D12 requires `SetResidencyPriority` to be called on committed
//! resources or on the owning `ID3D12Heap` (never on placed resources).
//!
//! So the tiers above put a committed texture or buffer for unordered access lower than
//! Windows would (`0x9000_0000` under `0xA001_0000`), take the size off the targets, and
//! leave the heaps of small copies of memory the GPU owns with the streamed textures.
//! `LEONIDA_RESIDENCY_PRIORITY=windows` ([`Ranks::Windows`]) mends the three: a committed
//! resource with one of those flags keeps what Windows gave it, and a heap that stands for
//! some (every heap set to [`Priority::Critical`] or [`Priority::Elevated`], and those
//! copies') gets what Windows would have given it with such a flag. It matters only once
//! what is ranked `NORMAL` is off the card. The rule was read in another port
//! (GPL-3.0-or-later, `docs/credits.md`); not measured yet, so not the default.
//!
//! `LEONIDA_RESIDENCY_TITLE_HEAP=1` ([`title_heap`]) does it for one of them alone, the
//! copy of the title's graphics heap, by the rank of the targets.
//!
//! Enabled by default; set `LEONIDA_RESIDENCY_PRIORITY=0` (or `off`/`false`/`no`)
//! to disable for A/B testing: the heaps then rank with the streamed textures too, which
//! is no test of the rule above.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESIDENCY_PRIORITY, D3D12_RESIDENCY_PRIORITY_HIGH, D3D12_RESIDENCY_PRIORITY_LOW,
    ID3D12Device, ID3D12Device1, ID3D12Heap, ID3D12Pageable, ID3D12Resource,
};
use windows::core::Interface;

/// Midpoint between `D3D12_RESIDENCY_PRIORITY_NORMAL` (`0x7800_0000`) and
/// `D3D12_RESIDENCY_PRIORITY_HIGH` (`0xA001_0000`).
const PRIORITY_ELEVATED: D3D12_RESIDENCY_PRIORITY = D3D12_RESIDENCY_PRIORITY(0x9000_0000_u32 as i32);

/// Residency tier for a committed resource or `ID3D12Heap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Priority {
    /// Render targets, depth-stencil buffers, frame-gen/sharpening surfaces,
    /// and card-local buffer heaps (`D3D12_RESIDENCY_PRIORITY_HIGH`).
    Critical,
    /// Shader-writable UAV textures, card UAV buffers, and CPU-visible VRAM
    /// buffers (strictly above WDDM `NORMAL`, below `Critical`).
    Elevated,
    /// System-memory upload, read-back, and shared staging allocations
    /// (`D3D12_RESIDENCY_PRIORITY_LOW`).
    Low,
}

impl Priority {
    #[inline]
    pub(crate) const fn raw(self) -> D3D12_RESIDENCY_PRIORITY {
        match self {
            Self::Critical => D3D12_RESIDENCY_PRIORITY_HIGH,
            Self::Elevated => PRIORITY_ELEVATED,
            Self::Low => D3D12_RESIDENCY_PRIORITY_LOW,
        }
    }

    #[inline]
    const fn bucket(self) -> usize {
        match self {
            Self::Critical => 0,
            Self::Elevated => 1,
            Self::Low => 2,
        }
    }
}

/// Applied residency priority calls by tier (`[Critical, Elevated, Low]`) plus failures.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Cleared once if the runtime reports `ID3D12Device1` / `SetResidencyPriority` unsupported.
static SUPPORTED: AtomicBool = AtomicBool::new(true);

fn flag_on(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(str::trim)
        .is_none_or(|v| {
            v != "0"
                && !v.eq_ignore_ascii_case("off")
                && !v.eq_ignore_ascii_case("false")
                && !v.eq_ignore_ascii_case("no")
        })
}

/// How the memory is ranked (`LEONIDA_RESIDENCY_PRIORITY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ranks {
    /// Nothing is set.
    Off,
    /// By the module's tiers.
    Tiers,
    /// The tiers, never under what Windows gives by itself.
    Windows,
}

fn ranks_of(value: Option<&std::ffi::OsStr>) -> Ranks {
    match value.and_then(|v| v.to_str()).map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("windows") => Ranks::Windows,
        _ if flag_on(value) => Ranks::Tiers,
        _ => Ranks::Off,
    }
}

fn ranks() -> Ranks {
    static RANKS: OnceLock<Ranks> = OnceLock::new();
    *RANKS.get_or_init(|| {
        let ranks = ranks_of(std::env::var_os("LEONIDA_RESIDENCY_PRIORITY").as_deref());
        tracing::info!(on = ranks != Ranks::Off, ?ranks, "residency: WDDM tiered residency priorities (LEONIDA_RESIDENCY_PRIORITY)");
        ranks
    })
}

/// Whether WDDM residency priority tagging is active (`LEONIDA_RESIDENCY_PRIORITY`, default on).
#[inline]
pub(crate) fn enabled() -> bool {
    ranks() != Ranks::Off
}

/// Whether the ranks go by [`Ranks::Windows`].
pub(crate) fn as_windows() -> bool {
    ranks() == Ranks::Windows
}

/// Windows' own rank of what the card writes, of `bytes`: `HIGH`, and the size in steps
/// of 10 MB in the 16 bits below it.
const fn windows_high(bytes: u64) -> D3D12_RESIDENCY_PRIORITY {
    let steps = bytes / 10_000_000;
    D3D12_RESIDENCY_PRIORITY(D3D12_RESIDENCY_PRIORITY_HIGH.0 | if steps > 0xFFFF { 0xFFFF } else { steps as i32 })
}

/// The rank of a heap of `bytes` set to `priority`.
const fn rank_of_heap(priority: Priority, bytes: u64, windows: bool) -> D3D12_RESIDENCY_PRIORITY {
    match priority {
        Priority::Critical | Priority::Elevated if windows => windows_high(bytes),
        _ => priority.raw(),
    }
}

/// Whether a committed resource of `flags` (as [`for_texture_flags`]') set to `priority`
/// keeps the rank Windows gave it.
const fn left_alone(priority: Priority, flags: u32, windows: bool) -> bool {
    windows && !matches!(priority, Priority::Low) && for_texture_flags(flags).is_some()
}

/// Whether the shared alias pool's heaps are tagged, from whether priorities
/// are on at all and the value of `LEONIDA_RESIDENCY_ALIAS_POOL` (unset is on).
fn alias_pool_wanted(priorities_on: bool, value: Option<&std::ffi::OsStr>) -> bool {
    priorities_on && flag_on(value)
}

/// Whether the shared alias pool's heaps (`crate::poolheap`, cards with a
/// budget under 10 GiB, `crate::cardmem::share_pool`) are tagged
/// [`Priority::Critical`], as the committed render targets and depth buffers
/// they stand for are (`LEONIDA_RESIDENCY_ALIAS_POOL`, default on, `0` turns
/// it off; needs `LEONIDA_RESIDENCY_PRIORITY` on).
///
/// Left at the default priority, that heap (about 0.5 GiB of every pass's
/// targets) ranks under the card buffer heaps and is what the system moves
/// to the PC's memory when a new heap needs room. In the reference build a
/// kernel trace of a run on a card of 8 GB showed a 512 MiB heap of aliased
/// placed resources at the default class moved off the card for two new
/// 128 MiB heaps of the high class, 22 failed moves back, and the wait for
/// the card at 90 to 128 ms a frame from then on. On by default since a run
/// there on a card of 8 GB compared the two: without it 25.9 fps fell to 7.7
/// with the wait for the card at 98 ms, with it 26.5 fps fell only to 18 to
/// 20 with the wait at 3 to 15 ms.
pub(crate) fn alias_pool() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = alias_pool_wanted(enabled(), std::env::var_os("LEONIDA_RESIDENCY_ALIAS_POOL").as_deref());
        tracing::info!(on, "residency: the shared alias pool's heaps at the render targets' priority (LEONIDA_RESIDENCY_ALIAS_POOL)");
        on
    })
}

/// The rank of the heap of the title's graphics heap's copy (174 MB that the shaders
/// of every frame read: `Host::uav_buffer_in_heap`, `Host::uav_buffer_in_mapped_heap`):
/// [`Priority::Critical`] with `LEONIDA_RESIDENCY_TITLE_HEAP=1`, else
/// [`Priority::Elevated`] as before (off by default until measured here; needs
/// `LEONIDA_RESIDENCY_PRIORITY` on).
///
/// Windows has classes of priority, and counts a value between two of them as the lower
/// one: `Elevated` is `NORMAL` to it, the cold textures' class. Seen here too, outside the
/// game (RTX 4070 Laptop 8 GB, driver 621.40): a card filled with heaps of 128 MB of the class
/// `HIGH` moved a heap of 176 MB that was read all the while to the PC's memory at
/// `0x9000_0000` as at `NORMAL`, counted it in that class, and read it in 15.2 ms for 1.9
/// before; at `HIGH` it stayed. In the port this comes from,
/// a card near its budget that had to take a new heap of 128 MB of the class `HIGH` moved
/// this heap to the PC's memory to make room, and it stayed there: on an RTX 5070 of 12 GB at
/// 1440p without an upscaler in 6 of 11 flights of its benchmark, for 2.9 ms a frame at the
/// same place of the route; at `HIGH` it stayed on the card in 5 of 5. Nothing changes while
/// the card has room: a priority only says who goes first.
///
/// Adapted from a GPL-3.0-or-later port (`docs/credits.md`).
pub(crate) fn title_heap() -> Priority {
    static ON: OnceLock<bool> = OnceLock::new();
    title_heap_rank(*ON.get_or_init(|| {
        let on = leonida_core::switch::on("LEONIDA_RESIDENCY_TITLE_HEAP");
        tracing::info!(on, "residency: the title's graphics heap at the render targets' priority (LEONIDA_RESIDENCY_TITLE_HEAP)");
        on
    }))
}

const fn title_heap_rank(on: bool) -> Priority {
    if on { Priority::Critical } else { Priority::Elevated }
}

/// Classifies a committed texture's `D3D12_RESOURCE_FLAGS` bitmask into a
/// residency tier, or `None` to leave read-only/streamed textures at WDDM's
/// default `NORMAL` priority.
///
/// Bit definitions match `D3D12_RESOURCE_FLAGS`:
/// `0x1` = `ALLOW_RENDER_TARGET`, `0x2` = `ALLOW_DEPTH_STENCIL`,
/// `0x4` = `ALLOW_UNORDERED_ACCESS`.
#[inline]
pub(crate) const fn for_texture_flags(flags: u32) -> Option<Priority> {
    const ALLOW_RENDER_TARGET: u32 = 1;
    const ALLOW_DEPTH_STENCIL: u32 = 2;
    const ALLOW_UNORDERED_ACCESS: u32 = 4;
    if flags & (ALLOW_RENDER_TARGET | ALLOW_DEPTH_STENCIL) != 0 {
        Some(Priority::Critical)
    } else if flags & ALLOW_UNORDERED_ACCESS != 0 {
        Some(Priority::Elevated)
    } else {
        None
    }
}

/// Sets the WDDM residency priority of a **committed** `ID3D12Resource`.
///
/// Must not be called on placed resources (call [`set_heap`] on their owning
/// `ID3D12Heap` instead).
pub(crate) fn set_resource(device: &ID3D12Device, resource: &ID3D12Resource, priority: Priority) {
    if !enabled() || !SUPPORTED.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: a plain query of a live resource.
    if as_windows() && left_alone(priority, unsafe { resource.GetDesc() }.Flags.0 as u32, true) {
        return;
    }
    if let Ok(pageable) = resource.cast::<ID3D12Pageable>() {
        set_pageable(device, &pageable, priority, priority.raw());
    }
}

/// Sets the WDDM residency priority of an `ID3D12Heap` (covering all resources
/// placed inside it). Whether the priority was set (`false` with priorities
/// off, unsupported, or the call failed).
pub(crate) fn set_heap(device: &ID3D12Device, heap: &ID3D12Heap, priority: Priority) -> bool {
    if !enabled() || !SUPPORTED.load(Ordering::Relaxed) {
        return false;
    }
    // SAFETY: a plain query of a live heap.
    let rank = rank_of_heap(priority, if as_windows() { unsafe { heap.GetDesc() }.SizeInBytes } else { 0 }, as_windows());
    heap.cast::<ID3D12Pageable>().is_ok_and(|pageable| set_pageable(device, &pageable, priority, rank))
}

/// Whether `rank`, of `priority`, was set.
fn set_pageable(device: &ID3D12Device, pageable: &ID3D12Pageable, priority: Priority, rank: D3D12_RESIDENCY_PRIORITY) -> bool {
    let Ok(device1) = device.cast::<ID3D12Device1>() else {
        if SUPPORTED.swap(false, Ordering::Relaxed) {
            tracing::info!("residency: ID3D12Device1 unavailable; leaving default residency priorities");
        }
        return false;
    };
    let objects = [Some(pageable.clone())];
    let priorities = [rank];
    // SAFETY: `objects` and `priorities` are valid 1-element arrays backed by a live pageable.
    let result = unsafe { device1.SetResidencyPriority(1, objects.as_ptr(), priorities.as_ptr()) };
    match result {
        Ok(()) => {
            COUNTS[priority.bucket()].fetch_add(1, Ordering::Relaxed);
            true
        }
        Err(e) if e.code() == E_NOTIMPL || e.code() == E_NOINTERFACE => {
            if SUPPORTED.swap(false, Ordering::Relaxed) {
                tracing::info!(error = %e, "residency: SetResidencyPriority unsupported; leaving default priorities");
            }
            false
        }
        Err(e) => {
            COUNTS[3].fetch_add(1, Ordering::Relaxed);
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Ordering::Relaxed) {
                tracing::debug!(error = %e, ?priority, "residency: SetResidencyPriority failed (said once)");
            }
            false
        }
    }
}

#[cfg(test)]
pub(crate) fn counts() -> [u64; 4] {
    [
        COUNTS[0].load(Ordering::Relaxed),
        COUNTS[1].load(Ordering::Relaxed),
        COUNTS[2].load(Ordering::Relaxed),
        COUNTS[3].load(Ordering::Relaxed),
    ]
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES,
        D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESIDENCY_PRIORITY_HIGH,
        D3D12_RESIDENCY_PRIORITY_LOW, D3D12_RESIDENCY_PRIORITY_MAXIMUM, D3D12_RESIDENCY_PRIORITY_MINIMUM,
        D3D12_RESIDENCY_PRIORITY_NORMAL, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON,
        D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_TEXTURE_LAYOUT_ROW_MAJOR, D3D12CreateDevice, ID3D12Device,
        ID3D12Heap, ID3D12Resource,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    use super::{
        Priority, Ranks, alias_pool_wanted, counts, flag_on, for_texture_flags, left_alone, rank_of_heap, ranks_of, set_heap,
        set_resource, title_heap_rank,
    };

    #[test]
    fn the_titles_graphics_heap_ranks_with_the_targets_where_asked() {
        let rank = |on, windows| rank_of_heap(title_heap_rank(on), 174 << 20, windows).0 as u32;
        assert_eq!(rank(false, false), 0x9000_0000, "as before");
        // Windows counts anything under `HIGH` as `NORMAL`: it gave way to every new heap at `HIGH`.
        assert_eq!(rank(true, false), D3D12_RESIDENCY_PRIORITY_HIGH.0 as u32);
        // Where the ranks go by Windows' own it has its size with it either way.
        assert_eq!([rank(false, true), rank(true, true)], [0xA001_0000 + 18; 2]);
    }

    #[test]
    fn as_windows_ranks_nothing_the_card_writes_goes_under_windows_own() {
        const HIGH: u32 = 0xA001_0000;
        let ranks = |v: Option<&str>| ranks_of(v.map(OsStr::new));
        assert_eq!([None, Some(""), Some("1"), Some(" Windows "), Some("0")].map(ranks), [
            Ranks::Tiers,
            Ranks::Tiers,
            Ranks::Tiers,
            Ranks::Windows,
            Ranks::Off
        ]);
        let heap = |p, bytes, windows| rank_of_heap(p, bytes, windows).0 as u32;
        for p in [Priority::Critical, Priority::Elevated] {
            assert_eq!(heap(p, 1_236 << 20, true), HIGH + 129, "its size in steps of 10 MB, as Windows counts it");
            assert_eq!(heap(p, u64::MAX, true), HIGH + 0xFFFF);
            assert_eq!(heap(p, 1_236 << 20, false), p.raw().0 as u32, "the tiers as they were");
        }
        assert_eq!(heap(Priority::Low, 1 << 30, true), Priority::Low.raw().0 as u32);
        for flags in [1, 2, 4, 5, 6] {
            assert!(left_alone(Priority::Elevated, flags, true) && !left_alone(Priority::Elevated, flags, false));
            assert!(!left_alone(Priority::Low, flags, true), "what is in the PC's memory");
        }
        assert!(!left_alone(Priority::Elevated, 0, true), "Windows ranks it with the cold textures");
    }

    #[test]
    fn env_flag_defaults_on_and_respects_disable_values() {
        assert!(flag_on(None));
        assert!(flag_on(Some(OsStr::new(""))));
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("on"))));
        assert!(flag_on(Some(OsStr::new("true"))));
        for off in ["0", "off", "OFF", "false", "FALSE", "no", "NO", " 0 ", "off\r\n", "\tfalse "] {
            assert!(!flag_on(Some(OsStr::new(off))), "{off:?} should disable residency priorities");
        }
    }

    #[test]
    fn the_alias_pool_switch_is_on_unless_turned_off() {
        // `alias_pool` reads LEONIDA_RESIDENCY_ALIAS_POOL through `alias_pool_wanted`: unset is on.
        assert!(alias_pool_wanted(true, None));
        for on in ["", "1", "on", "ON", "true", "Yes", " 1 ", "on\r\n"] {
            assert!(alias_pool_wanted(true, Some(OsStr::new(on))), "{on:?} should keep the alias pool's priority");
        }
        for off in ["0", "off", "OFF", "false", "no", " 0 ", "0\r\n"] {
            assert!(!alias_pool_wanted(true, Some(OsStr::new(off))), "{off:?} should leave the alias pool's priority alone");
        }
    }

    #[test]
    fn the_alias_pool_switch_needs_residency_priorities_on() {
        // With LEONIDA_RESIDENCY_PRIORITY off nothing is tagged, whatever the pool's own switch says.
        for value in [None, Some(OsStr::new("1")), Some(OsStr::new("on"))] {
            assert!(!alias_pool_wanted(false, value), "{value:?} must not tag the pool with priorities off");
        }
    }

    #[test]
    fn priority_ordering_stays_within_d3d12_guaranteed_range() {
        let min = D3D12_RESIDENCY_PRIORITY_MINIMUM.0 as u32;
        let low = Priority::Low.raw().0 as u32;
        let normal = D3D12_RESIDENCY_PRIORITY_NORMAL.0 as u32;
        let elevated = Priority::Elevated.raw().0 as u32;
        let critical = Priority::Critical.raw().0 as u32;
        let max = D3D12_RESIDENCY_PRIORITY_MAXIMUM.0 as u32;

        assert_eq!(low, D3D12_RESIDENCY_PRIORITY_LOW.0 as u32);
        assert_eq!(critical, D3D12_RESIDENCY_PRIORITY_HIGH.0 as u32);
        assert!(min < low);
        assert!(low < normal);
        assert!(normal < elevated);
        assert!(elevated < critical);
        assert!(critical < max);
    }

    #[test]
    fn texture_flags_classify_targets_uavs_and_read_only_textures() {
        // Plain read-only / streamed texture -> untouched WDDM NORMAL.
        assert_eq!(for_texture_flags(0), None);
        // Deny-shader-resource (0x8) without RT/DS/UAV -> untouched NORMAL.
        assert_eq!(for_texture_flags(0x8), None);
        // Render target, depth-stencil, or combined with UAV -> Critical.
        assert_eq!(for_texture_flags(0x1), Some(Priority::Critical));
        assert_eq!(for_texture_flags(0x2), Some(Priority::Critical));
        assert_eq!(for_texture_flags(0x1 | 0x4), Some(Priority::Critical));
        assert_eq!(for_texture_flags(0x2 | 0x4), Some(Priority::Critical));
        // Compute UAV-only texture -> Elevated.
        assert_eq!(for_texture_flags(0x4), Some(Priority::Elevated));
    }

    #[test]
    #[ignore = "requires a D3D12 device"]
    fn set_residency_priority_succeeds_for_all_tiers_on_hardware() {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain device creation on the default adapter.
        unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }
            .expect("D3D12CreateDevice failed");
        let device = device.expect("D3D12 device missing");

        let before = counts();

        // 1. Committed DEFAULT UAV buffer -> Elevated.
        let default_heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let uav_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 65536,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let mut uav_buf: Option<ID3D12Resource> = None;
        // SAFETY: plain committed buffer creation.
        unsafe {
            device.CreateCommittedResource(
                &default_heap,
                D3D12_HEAP_FLAG_NONE,
                &uav_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut uav_buf,
            )
        }
        .expect("CreateCommittedResource (default) failed");
        set_resource(&device, uav_buf.as_ref().unwrap(), Priority::Elevated);

        // 2. Committed UPLOAD buffer -> Low.
        let upload_heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_UPLOAD, ..Default::default() };
        let upload_desc = D3D12_RESOURCE_DESC { Flags: Default::default(), ..uav_desc };
        let mut upload_buf: Option<ID3D12Resource> = None;
        // SAFETY: plain committed upload buffer creation.
        unsafe {
            device.CreateCommittedResource(
                &upload_heap,
                D3D12_HEAP_FLAG_NONE,
                &upload_desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut upload_buf,
            )
        }
        .expect("CreateCommittedResource (upload) failed");
        set_resource(&device, upload_buf.as_ref().unwrap(), Priority::Low);

        // 3. Card ID3D12Heap -> Critical.
        let heap_desc = D3D12_HEAP_DESC {
            SizeInBytes: 65536,
            Properties: default_heap,
            Alignment: 0,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
        };
        let mut card_heap: Option<ID3D12Heap> = None;
        // SAFETY: plain heap creation.
        unsafe { device.CreateHeap(&heap_desc, &mut card_heap) }.expect("CreateHeap failed");
        set_heap(&device, card_heap.as_ref().unwrap(), Priority::Critical);

        let after = counts();
        assert_eq!(after[0] - before[0], 1, "Critical heap priority should succeed");
        assert_eq!(after[1] - before[1], u64::from(!super::as_windows()), "Elevated resource priority should succeed");
        assert_eq!(after[2] - before[2], 1, "Low resource priority should succeed");
        assert_eq!(after[3] - before[3], 0, "no SetResidencyPriority errors expected");
    }
}
