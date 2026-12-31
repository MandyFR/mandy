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

/// `LEONIDA_AB`: switches that change while the title runs, each phase's frame times logged.
#[cfg(all(windows, feature = "diagnostics"))]
mod ab;
mod abilities;
mod submitzones;
mod submitpath;
mod budget_notice;
mod brightness;
mod bringover;
mod buswrite;
pub mod framewaits;
#[cfg(feature = "aftermath")]
mod aftermath;
mod allocators;
mod ambient;
mod answers;
mod arc;
/// `LEONIDA_ANTILAG2=1`: AMD Anti-Lag 2.0 where the title's frame begins, on AMD cards.
mod antilag;
mod askwhy;
mod texheap;
mod barriers;
#[cfg(test)]
mod benchtool;
pub mod betweenruns;
pub mod by_generation;
mod byteviews;
mod pix;
mod made;
mod heaps;
mod heapreap;
mod ram;
mod sparse;
mod cardawake;
mod cardclock;
pub mod cardmem;
mod cardwrite;
mod hostmem;
mod unnamed;
mod unwritten;
mod copyshare;
mod poolheap;
mod ownedslab;
mod cardsave;
mod copyslab;
pub mod heapfeed;
/// What ends the host's render passes, counted.
#[cfg(feature = "diagnostics")]
mod passes;
pub mod pager;
pub mod pieces;
/// Streamed mip levels on the card, under handles (in the title's memory's place).
mod mipwaves;
mod agetrim;
mod mip_bias;
pub mod mips;
#[doc(hidden)]
pub mod tickrig;
mod bufobj;
mod byplace;
/// The title's freed view slots, held back from its pool while lists in flight can name them.
pub mod slotfree;
/// The presents' own queue, for leonida's own frame generation.
mod show_queue;
/// Diagnostics: what each host descriptor shows, and those that show a destroyed object.
mod shows;
mod shells;
/// Diagnostics: the slots a material's texture-index table names, by what each names.
#[cfg(feature = "diagnostics")]
pub mod tableslots;
pub mod bvh;
mod d3d12_runtime;
mod drivers_own;
mod driverthreads;
mod driverwork;
pub mod dlss;
pub mod dlssfg;
/// DLSS Neural Rendering (DLSS 5) over the upscaled picture, where asked for.
pub mod dlssnr;
/// Lone over-bright pixels clamped out of the upscaler's colour, off by default.
mod firefly;
/// Texels that are no number taken out of what the upscaler is given, on by default.
mod upscaler_clean;
pub use firefly::temporal::{
    ask as ask_reflection_sparkles, by_default as reflection_sparkles_by_default, variable as reflection_sparkles_variable,
};
/// NVIDIA Reflex 2 Frame Warp, experimental, off by default.
pub mod framewarp;
pub mod rr;
/// AMD FSR Ray Regeneration on Radeon RX 9000 cards, experimental, off by default.
pub mod regeneration;
/// The programs of the title's depth of field, listed; nothing acts on them yet.
pub mod dof;
pub mod mfg;
pub mod slfg;
pub mod xefg;
mod xess;
pub mod ffx;
pub mod fsr;
mod fsrfg;
mod fgcar;
mod firstalone;
mod mvfg;
pub mod capture;
pub mod photo;
pub mod console;
pub mod copyback;
#[cfg(feature = "diagnostics")]
mod constcheck;
mod counts;
#[cfg(feature = "diagnostics")]
pub mod passrec;
#[cfg(feature = "diagnostics")]
mod copystat;
/// The diagnostics build's counting allocator, for the binary to wrap its
/// own in.
#[cfg(feature = "diagnostics")]
pub use copystat::Counting;
pub use list::order_behind_earlier;
pub use pipeline::{uses_blend_factor, uses_stencil};
pub mod descriptor;
pub mod device;
mod draw;
mod drivercache;
mod emptypages;
pub mod disk;
pub mod ending;
mod deferrec;
mod demoted;
mod depth16;
#[cfg(any(test, pgo_gen))]
mod pgo_gate;
mod perf_flags;
mod viewahead;
mod viewpass;
pub use perf_flags::{mips_read_pool, opt_fence_wait, opt_pager_park};
mod pagein;
mod stallcost;
pub mod dxgi;
pub mod fence;
pub mod frame;
mod finals;
pub mod cardzones;
pub mod phaseorder;
mod phasedelay;
pub mod phasestats;
pub mod phasework;
mod fedback;
mod fedchanged;
mod fedsame;
mod fillclose;
mod flicker;
mod formatviews;
mod glasspanes;
mod hairtables;
mod halves;
pub mod hdr;
pub mod hwinfo;
pub(crate) mod hudless;
mod host;
pub mod nvapi;
pub mod indirect;
mod lamp_maps;
pub mod list;
#[cfg(feature = "diagnostics")]
mod loopreport;
#[cfg(feature = "diagnostics")]
mod meshreport;
mod meshfence;
mod pairdrawn;
mod meshrest;
mod fg_low;
pub(crate) mod fg_notice;
pub mod real_card;
pub mod refusal;
mod rt_notice;
mod rtmode;
pub use rtmode::rays_off;
pub use ambient::title_clock_at;
pub use rt_notice::in_the_world;
pub use stall::no_ghost;
/// A cap on the frames shown with DLSS frame generation, off unless asked for.
mod fgcap;
/// The waits of the thread that shows leonida's own generated pictures.
mod fgclock;
mod longsession;
mod lostbefore;
pub mod measured;
mod low_commit;
pub mod page_file;
pub use low_commit::ask as ask_memory_warning;
#[cfg(windows)]
pub mod nvprofile;
pub mod object;
pub mod overlay;
mod output_mode;
pub mod outside;
pub mod pipeline;
pub mod playing;
mod primitive;
mod published;
pub mod query;
pub mod queue;
mod queues;
mod radeon;
pub mod reflex;
mod reflex_cpu;
pub mod regions;
mod residency;
mod roomfirst;
pub mod resource;
mod cache_generations;
pub mod root;
pub mod rootsize;
mod rt;
mod sampler;
pub use sampler::{ask_aniso_16, ask_texture_sharpness, parse_texture_sharpness};
pub mod shader_cache;
pub(crate) mod raw_shadows;
pub mod shader_replace;
pub mod sharpen;
mod memory;
mod shadow;
mod viewguard;
mod safecopy;
mod nobuffer;
mod staging;
#[cfg(feature = "diagnostics")]
mod nullviews;
#[cfg(feature = "diagnostics")]
mod skinstat;
pub mod signature;
pub mod texevents;
#[cfg(feature = "diagnostics")]
mod pickwatch;
#[cfg(feature = "diagnostics")]
mod texlevels;
mod tdr;
mod texreuse;
mod texture;
mod titleviews;
pub mod planes;
pub mod color;
pub mod finish;
mod standing;
mod stoodin;
mod stall;
pub use stall::card_wait;
pub mod streamed;
pub mod tablefill;
mod vmcalls;
mod watch;
pub mod wcheap;
mod winlog;
pub mod wcdemand;
mod gamedisplay;
pub mod windowplace;
#[cfg(feature = "diagnostics")]
mod writers;

pub use host::{
    WindowMessageHandler, alt_enter, dispatch_presenter_message, on_alt_enter, on_every_report,
    on_failure, on_frame_thread, on_presenter_message, on_report, set_borderless,
    starts_borderless,
};
pub use output_mode::{set_default_present_cap, set_present_size};
pub use hostmem::title_wc_heap;
pub use driverthreads::go_to as driver_threads_go_to;
pub use ram::on_ram_relief;
pub use stall::held::{Lock as WatchedLock, is_free as lock_is_free, storage_reads_free};
pub use titleviews::title_memory_view;
/// For the runtime's changes of mapping (`leonida-hle` xmem): `f`, a call
/// that maps (`unmap` false) or takes away (true) a view of title memory,
/// timed with our own memory-map calls in diagnostics builds.
pub fn mapping_call<T>(unmap: bool, f: impl FnOnce() -> T) -> T {
    let _zone = if unmap {
        leonida_tracy::zone!("title memory: unmap a view")
    } else {
        leonida_tracy::zone!("title memory: map a view")
    };
    vmcalls::timed(f, |_| if unmap { vmcalls::Vm::Unmap } else { vmcalls::Vm::Map })
}
/// The runtime's memory-map calls other than mapping a view into a
/// placeholder and taking one away ([`mapping_call`]).
#[derive(Clone, Copy)]
pub enum MappingCall {
    /// Splitting a placeholder around a range before mapping a view there,
    /// or joining the placeholders a range lies over.
    Split,
}
/// For the runtime's other memory-map calls: `f`, a call of kind `kind`,
/// timed with our own memory-map calls in diagnostics builds; `ok` says
/// whether it did what it was asked (a split that failed is counted apart).
pub fn mapping_call_of<T>(kind: MappingCall, f: impl FnOnce() -> T, ok: impl FnOnce(&T) -> bool) -> T {
    let _zone = match kind {
        MappingCall::Split => leonida_tracy::zone!("title memory: split a placeholder"),
    };
    vmcalls::timed(f, |r| match kind {
        MappingCall::Split if ok(r) => vmcalls::Vm::Split,
        MappingCall::Split => vmcalls::Vm::SplitFailed,
    })
}
/// Diagnostics, for the runtime's changes of mapping: counts `n` under
/// `what` (0 scattered mappings, 1 their pages, 2 their runs of addresses
/// that follow one another, 3 pages mapped where they are shown already,
/// 4 placeholder splits not made as the range was known to be one
/// placeholder, 5 of those mappings failing all the same).
pub fn mapping_note(what: usize, n: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_note(what, n);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (what, n);
}
/// Where a change of title memory's mapping comes from ([`mapping_change`]).
#[derive(Clone, Copy)]
pub enum MappingOrigin {
    /// `XMemMapPhysicalPages` called by `XMemMapPhysicalPagesScatter`, page
    /// by page.
    Scatter,
    /// `XMemMapPhysicalPages` called by the title, returning to `at`; the
    /// title's image is at `image` (0 unknown).
    Title { at: usize, image: usize },
}
/// Diagnostics: one change of title memory's mapping from `origin`, mapping
/// (`map`) or clearing `pages` pages.
pub fn mapping_change(origin: MappingOrigin, map: bool, pages: u64) {
    #[cfg(feature = "diagnostics")]
    vmcalls::mapping_change(origin, map, pages);
    #[cfg(not(feature = "diagnostics"))]
    let _ = (origin, map, pages);
}
pub use watch::{
    ViewShort, kernel_write_begins, kernel_wrote, title_memory_comes_back, title_memory_reading, title_memory_remapped,
    title_memory_remapping,
    title_memory_view_again, title_memory_view_call, title_memory_view_cut, title_memory_view_short,
};

#[cfg(feature = "diagnostics")]
mod texture_first_use;
pub mod turns;
/// The title's calls noted on a list and carried out by another thread (`crate::list`'s notes).
pub mod notes {
    pub use crate::list::notes::{Phase, on, phase, rule};
}
pub mod hud_layout;
