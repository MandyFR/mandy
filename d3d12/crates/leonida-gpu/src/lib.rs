//! D3D12.X on host D3D12.
//!
//! D3D12.X records commands from code inlined into the title, which writes
//! packets into the command list while its put pointer is below a limit and
//! calls the list's method otherwise. Our lists keep the limits at zero, so
//! every command arrives here as a call, to be run on host D3D12. The
//! title's GPU addresses are CPU addresses (console memory is unified).
//!
//! [`device`] is the device object titles create, [`dxgi`] its adapter side,
//! [`resource`] heaps and resources, [`fence`] fences, [`queue`] command
//! queues, [`list`] command allocators and lists, [`descriptor`]
//! descriptor heaps, [`root`] root signatures, [`query`] query heaps,
//! [`signature`] command signatures, [`pipeline`] pipeline states,
//! [`frame`] frame pacing, [`object`] what all console graphics objects
//! share, [`console`] which console model the title sees. Planned:
//! `present` (swap chain).

// With `mimalloc` the process allocates through mimalloc. On Windows with
// diagnostics, copystat's counting allocator wraps the same backend instead.
#[cfg(all(feature = "mimalloc", not(all(windows, feature = "diagnostics"))))]
#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod commit_breakdown;
#[cfg(all(windows, feature = "aftermath"))]
mod aftermath;
#[cfg(all(windows, feature = "aftermath"))]
mod pix;
#[cfg(windows)]
mod antilag;
mod amd_default;
#[cfg(windows)]
mod ambient;
/// The ported file's name for the host's two queues: this crate already has a `queues` of its own (the graphics
/// queue `cardzones` numbers), so the ported one keeps a name that says where it comes from until it replaces it.
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod vodka_queues;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet: nothing calls it until the port's later steps
mod poolheap;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod tablefill;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod halves;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod ownedslab;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod constcheck;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod cullfirst;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod skinstat;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod submitzones;
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet
mod vmcalls;
/// The frame waits' survey: where the title's polls sleep and where a frame ends (`leonida-hle`'s `Sleep` finds its
/// place from the return address). Pairs with the audio and input threads' own waits.
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet: only `title_sleep` is taken so far
pub mod framewaits;
#[cfg(all(windows, feature = "vodka"))]
mod pending;
/// The layer's switches whose subsystem is not ported yet (`pending`): the
/// settings menu asks by these names, and each one answers that the option
/// is not in this build. Replaced by the real module as it lands.
#[cfg(all(windows, feature = "vodka", not(feature = "dlss")))]
pub use pending::dlss;
#[cfg(all(windows, feature = "vodka", not(feature = "rr")))]
pub use pending::rr;
#[cfg(all(windows, feature = "vodka", not(feature = "hud")))]
pub use pending::overlay;
#[cfg(all(windows, feature = "vodka"))]
pub use pending::{
    ask_display_mode, display_mode_status, dlssfg, on_every_report, on_report, reflex, sharpen,
};
/// The layer's panels over the picture: the performance panel and the tracking panel a build shows with
/// `LEONIDA_HUD=1` (feature `hud`).
#[cfg(all(windows, feature = "hud"))]
pub mod overlay;
#[cfg(feature = "rr")]
mod rr;
#[cfg(feature = "rr")]
mod vodka_barriers;
#[cfg(all(windows, feature = "diagnostics"))]
mod capture;
#[cfg(all(windows, feature = "diagnostics"))]
mod census;
#[cfg(all(windows, feature = "diagnostics"))]
mod shown;
pub mod classes;
#[cfg(windows)]
mod compiler;
#[cfg(windows)]
mod compose;
pub mod console;
#[cfg(all(windows, feature = "diagnostics"))]
mod copystat;
#[cfg(all(windows, feature = "diagnostics"))]
mod faultbook;
#[cfg(windows)]
mod cores;
pub mod descriptor;
pub mod device;
#[cfg(windows)]
mod drivercache;
#[cfg(windows)]
mod cardzones;
/// What the title records on this thread, for the card-time zones (`cardzones::title_records`): the title's
/// phases around a stretch of its recording, as the model's application hooks them.
#[cfg(windows)]
pub use cardzones::title_records;

/// The host queue `cardzones` numbers: the graphics queue. The copy queue
/// has no lists and carries no timestamps.
#[cfg(windows)]
pub(crate) mod queues {
    pub(crate) const GRAPHICS: usize = 0;
}
#[cfg(windows)]
mod draw;
#[cfg(windows)]
mod mesh_fallback;
#[cfg(any(windows, test))]
mod drops;
#[cfg(windows)]
mod rootcache;
pub mod dxgi;
pub mod fence;
#[cfg(windows)]
pub mod fillclose;
pub mod frame;
#[cfg(all(windows, feature = "diagnostics"))]
mod book;
#[cfg(windows)]
mod host;

/// Leonida: the pipelines of the book are being made at the title's menu (the precompilation switch): the title is
/// handed pads at rest and no keys until they are made (leonida-hle `gameinput`). Off unless that switch is on.
pub static PIPELINES_HOLD_INPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// LOCAL (11/26): the F1 settings menu is shown (host/menu.rs): the title gets no keyboard.
pub static SETTINGS_MENU_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Leonida: the game window holds the mouse for mouse look (leonida-hle `gameinput`): its window procedures hide the
/// cursor over the client area while this is set.
pub static MOUSE_CAPTURED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Leonida: the mouse wheel's turns over the game window while the F1 menu is open (`WM_MOUSEWHEEL`'s delta, added up
/// by the window procedures, taken by host/menu.rs); the title does not see them.
pub static MENU_WHEEL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Leonida: what a window procedure does with mouse message `message` (`wparam` its word parameter) while the F1
/// menu is open: the wheel is the menu's (added to [`MENU_WHEEL`]), and no mouse message reaches the title. True: it
/// was handled here (the procedure returns 0 without passing it on).
pub fn menu_takes_mouse(message: u32, wparam: usize) -> bool {
    const WM_MOUSEMOVE: u32 = 0x0200;
    const WM_MOUSEWHEEL: u32 = 0x020A;
    const WM_MOUSEHWHEEL: u32 = 0x020E;
    if !SETTINGS_MENU_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    if message == WM_MOUSEWHEEL {
        let delta = i32::from((wparam >> 16) as u16 as i16);
        MENU_WHEEL.fetch_add(delta, std::sync::atomic::Ordering::Relaxed);
    }
    (WM_MOUSEMOVE..=WM_MOUSEHWHEEL).contains(&message)
}
pub mod aspect;
#[cfg(windows)]
pub mod streamline;
#[cfg(windows)]
mod fg;
/// Leonida: AMD FSR 3 frame generation where DLSS Frame Generation does not run (`LEONIDA_FSR_FRAMEGEN`).
#[cfg(windows)]
mod fsr;
/// AMD's PC FSR 4 upscaler for the title's upscale on AMD cards (`LEONIDA_UPSCALE=fsr4`).
#[cfg(windows)]
mod fsr4;
#[cfg_attr(not(windows), allow(dead_code))]
mod smooth;
/// Hardware ray tracing (`LEONIDA_HW_RT=1`): DXR 1.1 structures for the
/// title's `XboxBvhBuilder` calls (`leonida-hle`'s `xboxbvh` module).
#[cfg(windows)]
pub mod hwrt;
#[cfg(windows)]
mod indirect;
#[cfg(test)]
mod adapter_class;
#[cfg(windows)]
mod inplace;
#[cfg(windows)]
mod poolshare;
#[cfg(windows)]
mod port_journal;
#[cfg(windows)]
mod port;
#[cfg(windows)]
mod heap_twin;
pub mod event_memory;
#[cfg(windows)]
#[allow(dead_code)] // until the pieces (`LEONIDA_EVENT_MEMORY`) take them
mod made;
#[cfg(windows)]
#[allow(dead_code)]
mod hostmem;
#[cfg(windows)]
#[allow(dead_code)]
mod heaps;
#[cfg(windows)]
#[allow(dead_code)]
mod sparse;
#[cfg(windows)]
#[allow(dead_code)] // the model's calls not made here yet (pieces, ray tracing)
pub mod pager;
#[cfg(windows)]
#[allow(dead_code)]
mod event_bilan;
// Leonida: the texture block of the title's own announcements (`LEONIDA_EVENT_MEMORY`).
#[cfg(windows)]
#[allow(dead_code)]
pub mod mips;
#[cfg(windows)]
#[allow(dead_code)]
pub mod texevents;
#[cfg(windows)]
#[allow(dead_code)]
pub mod cardmem;
#[cfg(windows)]
#[allow(dead_code)]
mod texheap;
#[cfg(windows)]
#[allow(dead_code)]
pub mod pieces;
#[cfg(windows)]
#[allow(dead_code)]
pub mod slotfree;
#[cfg(windows)]
#[allow(dead_code)]
mod shows;
#[cfg(windows)]
#[allow(dead_code)]
mod titleviews;
#[cfg(windows)]
#[allow(dead_code)]
mod formatviews;
#[cfg(windows)]
#[allow(dead_code)]
pub mod wcdemand;
#[cfg(windows)]
pub use hostmem::title_wc_heap;
#[cfg(all(windows, feature = "diagnostics"))]
#[allow(dead_code)]
mod texlevels;
#[cfg(all(windows, feature = "diagnostics"))]
#[allow(dead_code)]
mod nullviews;
#[cfg(all(windows, feature = "diagnostics"))]
#[allow(dead_code)]
mod writers;
pub(crate) mod regions;
pub(crate) mod event_bufobj;
pub mod wcheap;
pub mod event_rootsize;
#[cfg(windows)]
mod objfeed;
#[cfg(windows)]
mod staging;
#[cfg(windows)]
mod copy_queue;
pub mod copyback;
#[cfg(windows)]
mod barriers;
#[cfg(windows)]
mod heapfeed;
mod askwhy;
mod fresh_stats;
#[cfg(windows)]
pub mod view_slot_return;
#[cfg(all(windows, feature = "diagnostics"))]
pub mod tableslots;
#[cfg(windows)]
mod port_cbv;
#[cfg(windows)]
pub mod port_descriptors;
#[cfg(windows)]
mod land;
pub mod list;
#[cfg(windows)]
pub mod nvprofile;
// Leonida: LEONIDA_TEX_EVENTS=check, texture memory read against the title's streaming events (phase 0).
pub mod texcheck;
pub mod object;
pub mod pipeline;
#[cfg(windows)]
mod picked;
#[cfg(windows)]
mod pool;
#[cfg(all(windows, feature = "diagnostics"))]
mod popwatch;
#[cfg(windows)]
mod primitive;
pub mod query;
pub mod queue;
#[cfg(all(windows, feature = "diagnostics"))]
pub mod replay;
#[cfg(windows)]
mod residency;
#[cfg(windows)]
mod low_commit;
pub mod resource;
pub mod root;
pub mod rootsize;
pub mod bufobj;
pub mod heapevents;
#[cfg(windows)]
pub mod heap_feed;
#[cfg(windows)]
mod stretch;
#[cfg(all(windows, feature = "dlss"))]
mod dlss;
#[cfg(windows)]
mod safecopy;
#[cfg(windows)]
mod mip_bias;
#[cfg(windows)]
mod sampler;
#[cfg(windows)]
mod stall;
#[cfg(windows)]
pub mod shader_cache;
#[cfg(windows)]
mod shader_replace;
#[cfg(windows)]
mod memory;
#[cfg(windows)]
mod byteviews;
#[cfg(windows)]
mod shadow;
// Leonida: title memory the title's own pager says it will not write again (`LEONIDA_STREAMED_FINALS`).
#[cfg(windows)]
mod finals;
#[cfg(windows)]
pub mod streamed;
#[cfg(windows)]
mod tiles;
pub mod signature;
mod switch;
mod card_budget;
#[cfg(all(windows, feature = "diagnostics"))]
mod ab;
#[cfg(windows)]
mod tdr;
#[cfg(windows)]
mod texture;
pub mod timeline;
#[cfg(windows)]
pub mod title_range;
mod tablewrites;
mod tables_unchanged;
#[cfg(windows)]
pub mod titlewrite;
#[cfg(windows)]
mod upload;
#[cfg(windows)]
mod watch;
#[cfg(windows)]
mod texback;

#[cfg(windows)]
pub use host::on_failure;
#[cfg(windows)]
pub use host::chosen_card_memory;
#[cfg(windows)]
pub use host::on_frame_thread;
/// Reserves early write-watched arena space in [2^37, 2^40) and, when
/// [`title_range::keep`] is not holding [4 GiB, 2^37 - 64 KiB), the low-window
/// upload pool fallback; call after [`title_range::keep`] and before libraries
/// load.
#[cfg(windows)]
pub use upload::reserve_space as reserve_upload_space;

/// Leonida: the display's luminance `[min, max, max_full_frame]` in nits when `LEONIDA_HDR=1` and Windows shows
/// the display in HDR (the title is then told HDR is enabled); `None` otherwise, and with the switch off the
/// display is not asked at all.
#[cfg(windows)]
pub fn hdr_display_info() -> Option<[f32; 3]> {
    host::hdr::display_info()
}
#[cfg(not(windows))]
pub fn hdr_display_info() -> Option<[f32; 3]> {
    None
}

/// Whether `switch` is on now, if it is one of those `LEONIDA_AB` turns on and
/// off while the title runs (`ab`).
#[cfg(all(windows, feature = "diagnostics"))]
pub fn switched(switch: &str) -> Option<bool> {
    ab::pick(switch)
}

/// `hook` is told each change of a switch that [`switched`] can name, after it changed, with its
/// new value: for what another crate keeps by such a switch that a look at each use cannot follow.
#[cfg(all(windows, feature = "diagnostics"))]
pub fn ab_on_change(hook: fn(&str, bool)) {
    ab::on_change(hook);
}

/// What the frame is at (`copystat::phase`), for the sampling profiler.
#[cfg(all(windows, feature = "diagnostics"))]
pub fn frame_phase() -> u32 {
    copystat::phase()
}
#[cfg(windows)]
pub use poolshare::alias_pool_section;
#[cfg(windows)]
pub use inplace::{title_memory_aliases, title_memory_freeing, title_memory_section, title_memory_section_gone, title_memory_view};
#[cfg(windows)]
pub use shadow::{
    title_memory_gpu_read_only, title_memory_is_gpu_read_only, title_memory_is_write_combined,
    title_memory_noncoherent, title_memory_write_combined,
};
/// With `LEONIDA_HEAP_TWIN=1`: whether the reservation of `size` bytes with allocation type `kind` is the
/// title's graphics heap of the known build, which `xmem` then makes private memory (`heap_twin`; after
/// Darner's heap twin, GPL-3.0-or-later). False without the switch.
#[cfg(windows)]
pub fn heap_twin_wanted(kind: u32, size: usize) -> bool {
    heap_twin::wanted(kind, size)
}

/// The title's graphics heap is private memory the kernel watches at `[at, at + len)` (`xmem`,
/// [`heap_twin_wanted`]): its part after the first bytes gets a twin in the card's memory.
#[cfg(windows)]
pub fn title_heap_private(at: usize, len: usize) {
    heap_twin::heap_private(at, len);
}

/// The title reserved `size` bytes at `at` with allocation type `kind` in its 32-bit space (`xmem`): with
/// `LEONIDA_EVENT_MEMORY`, the known graphics heap's part to be fed by the title's announcements is noted
/// (`heapfeed`). Nothing without the switch.
#[cfg(windows)]
pub fn event_heap_reserved(kind: u32, at: usize, size: usize) {
    heapfeed::reserved(kind, at, size);
}

/// The title reserved `size` bytes at `at` with these arguments of `XMemVirtualAlloc`, the title's own (its allocation
/// type and protection as it gave them, console bits included, which the host's lack): with `LEONIDA_EVENT_MEMORY`, the
/// write-combined heap's and the GPU coherent reservations are noted for the buffer objects (`regions`). `xmem` tells
/// the title's own behind its switch; otherwise the host's, and nothing is noted.
pub fn title_memory_reserved(at: usize, size: usize, kind: u32, flags: u64, protect: u32) {
    regions::reserved(at, size, kind, flags, protect);
}

/// Whether all of `[at, at + size)` lies in a reservation [`title_memory_reserved`] noted: `(as the write-combined
/// heap's, as GPU coherent)` (`regions::in_wc_heap`, `regions::in_coherent`). For `xmem`'s tests, which make the
/// title's reservations through its handler and see this crate from outside.
pub fn title_memory_reserved_as(at: usize, size: usize) -> (bool, bool) {
    (regions::in_wc_heap(at, size), regions::in_coherent(at, size))
}

/// What the loader's detours of the title's announcements that its graphics heap is written call
/// (`LEONIDA_EVENT_MEMORY`, `leonida_loader::heap_events`; each returns at once without the switch).
#[cfg(windows)]
pub mod event_feed {
    pub use crate::heapfeed::{Event, Region, cards_own, flipped, hooked, on, regions, transient_pool, written};
}

#[cfg(windows)]
pub use watch::{
    kernel_writing, remap_boost, title_memory_allocated, title_memory_freed, title_memory_freed_gathered, title_memory_reading, title_memory_scatter_freed_gathered, title_memory_remapped,
    title_memory_remapping, title_memory_remapping_of, title_memory_splitting, title_memory_unmapping, title_memory_written,
    writing as kernel_will_write,
};

/// Whether the switch `name` is on: the variable is set, and is neither `0` nor `off` (trimmed). An earlier port's
/// helper, kept for the files it brought, which ask by a name they carry instead of a literal ([`switch`] reads the
/// literals of this crate's own switches). Read on each call; each file that asks caches its answer.
#[cfg(feature = "vodka")]
#[allow(dead_code)] // not wired yet: the ported file that asks it (cullfirst) is not called
fn enabled_by_default(name: &str) -> bool {
    !std::env::var(name).is_ok_and(|value| {
        let value = value.trim();
        value == "0" || value.eq_ignore_ascii_case("off")
    })
}
