//! Draws on the host GPU (decision 0007, step 3). A list keeps the state
//! the title sets for its draws (pipeline, descriptor heaps, root
//! arguments, vertex and index buffers, targets); each draw then brings the
//! host list up to date: the host pipeline and our root signature, the
//! user data the translated shaders read, the host copies of the buffers
//! and descriptors they read, and the states of the textures involved.
//! State the host keeps across draws (viewports, scissors, blend factor,
//! stencil reference, topology, targets) is set on the host list as the
//! title sets it.

use std::sync::atomic::{AtomicU64, Ordering};

use leonida_shader::{ResourceType, RootType, UsedResource};

use crate::askwhy::{Ask, Who};
use crate::descriptor::View;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::Interface;

use crate::host::HostList;
use crate::object::This;
use crate::pipeline::first_bind::FirstBind;
use crate::pipeline::host::HostPipeline;
use crate::tablefill::Described;

pub(crate) mod constend;
pub(crate) mod constonce;
pub(crate) mod omdedup;
pub(crate) mod rawviews;
mod shiftcheck;
mod books;
mod pickedby;
pub(crate) mod stagedmemo;
pub(crate) mod targetviews;
pub(crate) mod transient;

use stagedmemo::{StagedMemo, StagedScope};
use transient::{TransientMode, TransientTableCache};

/// A root argument as the title set it.
#[derive(Debug, Clone, Default)]
enum Root {
    #[default]
    None,
    /// A descriptor table's first descriptor (an address in a heap).
    Table(u64),
    Constants(Vec<u32>),
    /// A root view's GPU address, and the size the engine's setter stored
    /// for it right before the bind (`crate::rootsize`; 0: none).
    View(u64, u64),
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct VertexView {
    address: u64,
    size: u32,
    stride: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IndexView {
    address: u64,
    size: u32,
    format: u32,
}

/// What a depth view does with its texture ([`depth_state`]): writes it
/// or only tests it, as the legacy state of each
/// (`crate::host::HostList::uses`).
const DEPTH_WRITE: u32 = 0x10;
const DEPTH_READ: u32 = 0x20;

thread_local! {
    /// While a stage's tables are walked (`State::bind`): whether that
    /// stage's shader can store to buffers (`Translated::stores`).
    static STORES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// The grid of pixels last read after a draw on this thread
    /// (`State::cells_after`): the host list, the target and the grid's
    /// first slot. The next draw there takes it as its "before".
    #[cfg(feature = "diagnostics")]
    static CELLS_READ: std::cell::Cell<(usize, usize, u64)> = const { std::cell::Cell::new((0, 0, 0)) };
    /// While a draw or dispatch is prepared (`State::bind`): the title
    /// textures its views move to unordered access, and those it reads
    /// through a view in another format that is a view of the texture
    /// itself (`crate::formatviews`).
    static CAST_USE: std::cell::RefCell<CastUse> = const {
        std::cell::RefCell::new(CastUse {
            written: Vec::new(),
            #[cfg(feature = "diagnostics")]
            read: Vec::new(),
            #[cfg(feature = "diagnostics")]
            both: false,
        })
    };
}

/// Pixel shaders whose one draw the title keeps, by the first 16 hex digits
/// of their hash as the frame listings print it: six forms of a character's
/// decorations (every form is known by its name too, `pipeline::make`'s
/// `decorates`; they draw into a 256x256 corner of 2048x2048 targets and name
/// no texture in a table) and six tables of the lighting.
pub(crate) const BAKE_PIXEL_SHADERS: [&str; 12] = [
    // PS_BakeDecorations_*
    "c0a7fe77b1862e10",
    "0d1575a396dfe513",
    "b7cfd8dda91ebb6b",
    "280967ad158cee0b",
    // PS_DecorationBlend_* (one-time character decoration passes, #335)
    "fcee612943c008e0",
    "d126bcae5d5d8d26",
    // One-time env BRDF / area light / hair phase LUT integration (e4d137db, #335):
    // dropped once, these targets stay zeroed (black skin, crushed interiors).
    "a467d848ace5810d",
    "8992ac65c3b6b5eb",
    "f9b6e2728e0628b0",
    "1b86ffadd1d70850",
    "8919e24c5ce2816a",
    "2a0d503ba0532798",
];

// A buffer range a shader names through an unordered access view is given
// to shaders as written (snapshot before the submission, compare and write
// back after) only if that shader's code can store to buffers. The title
// binds buffers its shaders only read through such views, and every range
// declared costs a snapshot and a compare of its bytes: 3.97 GB a frame in
// 31 submissions, 0.49 s of snapshots and 0.28 s of comparing.

/// Whether a draw whose quad sample mask enables `pixels` of the quad's four is
/// left out rather than drawn whole while its variant is made: one pixel at
/// most, and a first stage that stores nothing ([`State::faint_unmade`]).
fn faint(pixels: u32, stores: bool) -> bool {
    pixels <= 1 && !stores
}

/// Whether the title pipeline `this` has no quad mask variant that `fits` a draw and may still get
/// one: a variant whose making ended without a pipeline is not waited for.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
/// `base`: the first bind of `this`'s own ([`crate::pipeline::quad_pipeline`]).
fn variant_awaited(this: This, base: &FirstBind, fits: impl FnOnce(&HostPipeline) -> bool) -> bool {
    match crate::pipeline::quad_pipeline(this, base) {
        Some(variant) => !fits(variant),
        None => !crate::pipeline::quad_refused(this),
    }
}

/// Sets `pso`, `p`'s own (`own`) or its raw form, on the host list. False: its first bind would be made beside the making
/// of a pipeline with a program in common (`crate::pipeline::apart`) and the draw may go without: nothing is set, and
/// it is drawn some frames later.
#[inline]
fn sets_pipeline(
    list: &HostList,
    p: &HostPipeline,
    pso: &windows::Win32::Graphics::Direct3D12::ID3D12PipelineState,
    own: bool,
    may_go_without: impl Fn() -> bool,
) -> bool {
    {
        let _work = crate::phasework::enter(crate::phasework::Kind::CardPipeline);
        let l = &list.list;
        let set = || {
            l.goes_on_with(&p.name);
            // SAFETY: an open list and a live pipeline (a raw one lives for the run).
            unsafe { if p.mesh { l.set_mesh_pipeline(pso) } else { l.SetPipelineState(pso) } }
        };
        // (Nearly every draw: a pipeline bound before costs one load here.)
        if !own || p.first_bind.is_bound() {
            set();
        } else if !sets_first(list, p, pso, may_go_without, set) {
            return false;
        }
    }
    list.binds_pipeline(pso, &p.root, &p.name);
    true
}

/// [`sets_pipeline`] of one that was not bound yet, by `set`.
#[cold]
#[inline(never)]
fn sets_first(
    list: &HostList,
    p: &HostPipeline,
    pso: &windows::Win32::Graphics::Direct3D12::ID3D12PipelineState,
    may_go_without: impl Fn() -> bool,
    set: impl FnOnce(),
) -> bool {
    use crate::pipeline::first_bind::Bound;
    let shaders = p.stages.iter().map(|s| s.shader.hash.as_str());
    match p.first_bind.run(pso.as_raw() as usize, shaders, may_go_without, set) {
        Bound::Done => true,
        Bound::First => {
            list.binds_first(p.first_bind.told());
            true
        }
        Bound::LeftOut => false,
    }
}

/// `LEONIDA_FAINT_FADE` (on; takes effect on restart).
fn faint_fade() -> bool {
    if let Some(on) = crate::flicker::turn("LEONIDA_FAINT_FADE") {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::perf_flags::default_on("LEONIDA_FAINT_FADE").0)
}

/// What the quad sample mask does to a draw ([`State::quad_class`]).
#[derive(Clone, Copy)]
enum Quad {
    /// Every pixel of the quad as the pipeline's own sample mask has it: drawn
    /// with the pipeline.
    Whole,
    /// Bit `(x & 1) | (y & 1) << 1` set: the pixel at window position (x, y)
    /// has a sample enabled; and whether a pixel has some of its samples but
    /// not all (drawn as if all were: the variant kills whole pixels).
    Pixels(u32, bool),
}

/// Diagnostics: the quad sample mask's counts ([`quad_report`]).
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy)]
enum QuadN {
    /// Per frame: masks set, of them not all enabled, of those put back by a
    /// pipeline set before a draw used them, and of those a draw used (of
    /// several set before one draw, the last).
    Set,
    SetOther,
    ResetUnused,
    UsedSets,
    /// Per frame: draws with a mask other than their pipeline's, by the
    /// pixels of the quad it enables (none: drawn for what their first stage
    /// stores), then 1 to 4.
    Pixels0,
    Pixels1,
    Pixels2,
    Pixels3,
    Pixels4,
    /// Per frame: of those, drawn with the variant, drawn whole, and with a
    /// pixel of only some of its samples; draws not recorded (no pixel).
    Variant,
    Whole,
    Partial,
    Skipped,
    /// Since the start: pixel programs' variants translated, of programs the
    /// console depth-tests before they run, of those storing through views;
    /// variant pipelines made, of them given a pixel stage.
    Translated,
    TranslatedFirst,
    TranslatedFirstStores,
    Made,
    MadeStage,
}

#[cfg(feature = "diagnostics")]
static QUAD: [AtomicU64; 18] = [const { AtomicU64::new(0) }; 18];

#[cfg(feature = "diagnostics")]
fn quad_count(n: impl Into<usize>, by: u64) {
    QUAD[n.into()].fetch_add(by, Ordering::Relaxed);
}

#[cfg(feature = "diagnostics")]
impl From<QuadN> for usize {
    fn from(n: QuadN) -> usize {
        n as usize
    }
}

/// Diagnostics: a pixel program's quad mask variant was translated; whether the
/// console depth-tests the program before it runs, and whether it stores.
#[cfg(feature = "diagnostics")]
pub(crate) fn quad_variant_translated(first: bool, stores: bool) {
    quad_count(QuadN::Translated, 1);
    if first {
        quad_count(QuadN::TranslatedFirst, 1);
        if stores {
            quad_count(QuadN::TranslatedFirstStores, 1);
        }
    }
}

/// Diagnostics: a quad mask variant pipeline was made; whether it was given a
/// pixel stage.
#[cfg(feature = "diagnostics")]
pub(crate) fn quad_variant_made(stage: bool) {
    quad_count(QuadN::Made, 1);
    if stage {
        quad_count(QuadN::MadeStage, 1);
    }
}

/// Diagnostics: each distinct quad sample mask value, the first time it is set
/// (at most 1,024 of them).
#[cfg(feature = "diagnostics")]
fn quad_value_seen(mask: u64) {
    static SEEN: std::sync::Mutex<Option<crate::host::FastSet<u64>>> = std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = seen.get_or_insert_with(Default::default);
    if seen.len() < 1024 && seen.insert(mask) {
        let fields = [0, 1, 2, 3].map(|i| format!("{:#06x}", (mask >> (16 * i)) & 0xffff));
        tracing::debug!(
            frame = crate::frame::current(),
            "quad sample mask: first set: {mask:#018x} (by pixel of the quad, x even y even, x odd y even, x even y \
             odd, x odd y odd: {})",
            fields.join(" ")
        );
    }
}

/// The quad sample mask lines (diagnostics), per frame and since the start.
#[cfg(feature = "diagnostics")]
fn quad_report(frames: f64) {
    use QuadN::*;
    let take = |n: QuadN| QUAD[n as usize].swap(0, Ordering::Relaxed) as f64 / frames;
    let [set, other, reset, used] = [Set, SetOther, ResetUnused, UsedSets].map(take);
    let [p0, p1, p2, p3, p4] = [Pixels0, Pixels1, Pixels2, Pixels3, Pixels4].map(take);
    let [variant, whole, partial, skipped] = [Variant, Whole, Partial, Skipped].map(take);
    let total = |n: QuadN| QUAD[n as usize].load(Ordering::Relaxed);
    tracing::debug!(
        "  quad sample mask, per frame: {set:.1} set ({other:.1} not all enabled, {used:.1} of those used by a draw, \
         {reset:.1} put back by a pipeline set before any draw used them); draws with a mask other than their \
         pipeline's: {:.1} by the pixels of the quad enabled: 1 {p1:.1}, 2 {p2:.1}, 3 {p3:.1}, 4 (fewer samples) \
         {p4:.1}, none {p0:.1} (drawn for their stores); {variant:.1} drawn with the variant, {whole:.1} drawn whole \
         (its variant not made yet, or none), {partial:.1} with a pixel of only some of its samples enabled (drawn as \
         all of them); {skipped:.1} draws not recorded (no pixel enabled); since the start: {} pixel programs' \
         variants translated ({} of programs the console depth-tests before they run, {} of those storing through \
         views, which the variant runs for pixels the depth test rejects), {} variant pipelines made ({} given a pixel \
         stage)",
        p0 + p1 + p2 + p3 + p4,
        total(Translated),
        total(TranslatedFirst),
        total(TranslatedFirstStores),
        total(Made),
        total(MadeStage),
    );
}

/// The indirect lines (diagnostics): root views inside list blocks, per
/// frame.
#[cfg(feature = "diagnostics")]
pub(crate) fn window_report(frames: f64) {
    split_report(frames);
    quad_report(frames);
    let views = UPLOAD_VIEWS[0].swap(0, Ordering::Relaxed);
    let bytes = UPLOAD_VIEWS[1].swap(0, Ordering::Relaxed);
    if views > 0 {
        tracing::debug!(
            "  root views inside a block their list handed out (the list's allocation method): {:.1} a frame, {:.3} MB \
             a frame of blocks shown from the list's upload memory, no copy of title memory",
            views as f64 / frames,
            bytes as f64 / 1e6 / frames,
        );
    }
}

/// Diagnostics: an unordered access view a command binds, as
/// [`State::note_views`] tells them apart: title memory `[start, end)`, or a
/// texture by the title's resource (a placed one by its memory's address).
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewKey {
    Range(u64, u64),
    Texture(usize),
}

#[cfg(feature = "diagnostics")]
impl ViewKey {
    /// Whether the two name memory in common.
    fn meets(&self, other: &ViewKey) -> bool {
        match (self, other) {
            (ViewKey::Range(a, b), ViewKey::Range(c, d)) => a < d && c < b,
            (ViewKey::Texture(a), ViewKey::Texture(b)) => a == b,
            _ => false,
        }
    }
}

/// Diagnostics: a view bound in a host list: the title's barrier calls
/// ordering execute-indirect recorded into the list before its last bind,
/// and the barrier calls of any kind before its last bind by a command
/// that may store, if one did (`crate::barriers::epochs`).
#[cfg(feature = "diagnostics")]
struct Bound {
    key: ViewKey,
    ordering: u64,
    stored: Option<u64>,
}

/// Diagnostics: the unordered access views bound in one host list (its
/// number, [`HostList::id`]), whether an indirect execution of the title's
/// record was recorded into it, and the keys of the command in hand.
#[cfg(feature = "diagnostics")]
#[derive(Default)]
struct Views {
    list: u64,
    bound: Vec<Bound>,
    indirect: bool,
    keys: Vec<ViewKey>,
}

#[cfg(feature = "diagnostics")]
impl crate::host::Reuse for Views {
    fn reuse(&mut self) {
        self.list = 0;
        self.bound.reuse();
        self.indirect = false;
        self.keys.reuse();
    }
}

/// The program that copies a lamp's kept shadow map is known by what its table has, not by its name alone.
#[cfg(test)]
#[test]
fn a_dispatch_that_fills_a_lamps_map_is_told_by_its_table() {
    use crate::descriptor::{create_srv, create_uav};
    use crate::lamp_maps::COPY;
    use crate::resource::latetwin::device_tests::held_title_with;
    const DEPTH_AND_UNORDERED: u32 = 6;
    const COLOUR_AND_UNORDERED: u32 = 5;
    let maps = [[768, 768], [768, 768], [2048, 8192], [1024, 1024]];
    let flags = [DEPTH_AND_UNORDERED, DEPTH_AND_UNORDERED, DEPTH_AND_UNORDERED, COLOUR_AND_UNORDERED];
    let titles: Vec<_> = maps.into_iter().zip(flags).map(|(size, flags)| held_title_with(53, 3, size, flags)).collect();
    let [kept, lamps, suns, colour] = [0, 1, 2, 3].map(|i| titles[i].0 as This);
    // A table of the title's: a view in each 32 bytes.
    let mut slots = [[0u64; 4]; 3];
    let slot = |slots: &mut [[u64; 4]; 3], i: usize| slots[i].as_mut_ptr() as u64;
    let null = std::ptr::null();
    let mut state = Box::<State>::default();
    let table = Root::Table(slot(&mut slots, 0));
    set(state.roots(true), 0, table);
    assert_eq!(state.map_filled_by(COPY), None, "an empty table");
    create_srv(null, kept, null.cast(), slot(&mut slots, 0));
    create_uav(null, lamps, null, null.cast(), slot(&mut slots, 1));
    assert_eq!(state.map_filled_by(COPY), Some(lamps));
    assert_eq!(state.map_filled_by("bad01f53f53248e5"), None, "another program with the same table");
    for (other, what) in [(suns, "the sun's map"), (colour, "a colour texture in its place")] {
        create_uav(null, other, null, null.cast(), slot(&mut slots, 1));
        assert_eq!(state.map_filled_by(COPY), None, "{what}");
    }
    create_srv(null, lamps, null.cast(), slot(&mut slots, 1));
    assert_eq!(state.map_filled_by(COPY), None, "a table with no unordered access");
    set(state.roots(true), 0, Root::None);
    assert_eq!(state.map_filled_by(COPY), None, "no table");
}

#[cfg(test)]
#[test]
#[ignore = "requires D3D12; a real shader-visible heap, no title"]
fn a_list_of_an_earlier_task_takes_the_heap_pass_again() {
    let heap = crate::descriptor::test_view_heap();
    // Whether task `number`'s list took the pass.
    let takes = |number: u32| {
        let recording = crate::phaseorder::recording(number, true);
        let list = crate::host::host().unwrap().new_list().unwrap();
        let mut state = Box::<State>::default();
        state.set_heaps(&[std::ptr::from_ref(heap.as_ref()).cast()]);
        let before = HEAP_BUFFER_PASSES.load(Ordering::Relaxed);
        assert_eq!(state.heap_buffers(&list), heap.host().unwrap().strides_gpu());
        assert!(recording.noted().asked);
        list.close();
        list.release();
        HEAP_BUFFER_PASSES.load(Ordering::Relaxed) != before
    };
    crate::phaseorder::run_started();
    assert_eq!([40, 50, 3, 9, 1].map(takes), [true, false, true, false, true]);
}

#[cfg(test)]
#[test]
#[ignore = "requires D3D12; two real shader-visible heaps, no title"]
fn every_rebound_stride_table_lives_until_the_list_is_released() {
    let list = crate::host::host().unwrap().new_list().unwrap();
    let heaps = [crate::descriptor::test_view_heap(), crate::descriptor::test_view_heap()];
    let mut state = Box::<State>::default();
    for heap in &heaps {
        state.set_heaps(&[std::ptr::from_ref(heap.as_ref()).cast()]);
        let host = heap.host().unwrap();
        assert_eq!(state.heap_buffers(&list), host.strides_gpu());
    }
    for heap in &heaps {
        assert!(list.kept_for_test(heap.host().unwrap().strides_buffer().unwrap()));
    }
    list.close();
    list.release();
    for heap in &heaps {
        assert!(!list.kept_for_test(heap.host().unwrap().strides_buffer().unwrap()));
    }
    let host_pointers: Vec<usize> = heaps
        .iter()
        .map(|heap| std::ptr::from_ref(heap.host().unwrap()) as usize)
        .collect();
    {
        let mut guard = HEAP_PICKS.lock().unwrap_or_else(|e| e.into_inner());
        let picks = guard.get_or_insert_with(Default::default);
        for &at in &host_pointers {
            picks.entry(at).or_insert_with(Picks::default);
        }
    }
    drop(heaps);
    let guard = HEAP_PICKS.lock().unwrap_or_else(|e| e.into_inner());
    for &at in &host_pointers {
        assert!(
            !guard.as_ref().is_some_and(|picks| picks.contains_key(&at)),
            "a destroyed heap's picks must go"
        );
    }
}

/// What one title list has set, and what its host list was last given.
#[derive(Default)]
pub(crate) struct State {
    hud_radar_group: u8,
    pipeline: usize,
    /// View heap, sampler heap.
    heaps: [usize; 2],
    graphics: Vec<Root>,
    compute: Vec<Root>,
    vertex: [VertexView; 32],
    index: IndexView,
    /// Bound render target and depth resources, for their host states.
    targets: Vec<usize>,
    depth: usize,
    /// The bound targets as one number, for the zones of the card's time
    /// (`crate::cardzones::mark`): another set, another zone.
    targets_key: u64,
    /// What the bound depth view needs of its texture ([`depth_state`]):
    /// `DEPTH_WRITE` or `DEPTH_READ`.
    depth_state: u32,
    /// The host list's last uses of its textures (`HostList::uses_key`)
    /// and the depth view's use when the targets were last noted as used:
    /// while both are the same they are not noted again
    /// ([`State::targets_used`]). Dropped whenever the targets are set.
    targets_noted: Option<((u64, u64), u32)>,
    /// The title's primitive topology (the host's may differ).
    topology: u32,
    /// What the title set that goes straight onto the host list, kept for
    /// the host list that continues this one after a cut ([`State::replay`]):
    /// whether a topology was set, the render target and depth handles, the
    /// viewports, the scissors, the blend factor and the stencil reference.
    topology_set: bool,
    target_handles: Vec<u64>,
    depth_handle: u64,
    targets_set: bool,
    /// The views those handles named when the title set the targets: what
    /// the host list is given when the targets are set on it again
    /// ([`State::set_again`]), whatever the title wrote into the
    /// descriptors since.
    target_views: Vec<crate::descriptor::RtvRecord>,
    /// What the state set last on the host list as its targets
    /// (`LEONIDA_TARGETS_DEDUP`, [`omdedup`]).
    targets_sent: omdedup::Sent,
    /// With `LEONIDA_TARGET_VIEW_CACHE`, the host views of targets the
    /// state made, kept for the same views ([`targetviews`]).
    target_cache: targetviews::TargetViews,
    depth_view: Option<crate::descriptor::RtvRecord>,
    viewports: Vec<D3D12_VIEWPORT>,
    scissors: Vec<RECT>,
    /// Reused output for the HUD's projected scissors; avoids one Vec allocation per draw.
    hud_scissors: Vec<RECT>,
    blend: Option<[f32; 4]>,
    stencil: Option<u32>,
    depth_bounds: Option<[f32; 2]>,
    /// The quad sample mask the title set since it last set a pipeline
    /// ([`State::set_quad_mask`]); none: the pipeline's own sample mask on all
    /// four pixels of the quad. A host list that continues this one after a
    /// cut needs nothing of it: every draw picks its pipeline and sets the
    /// mask's dword ([`State::quad_pipeline`]).
    quad_mask: Option<u64>,
    /// What the mask does to a draw with the host pipeline at this address
    /// ([`State::quad_class`]), until the title sets a mask or a pipeline.
    quad_classed: Option<(usize, Quad)>,
    /// The pixels of the quad the draw being bound enables, for its pixel
    /// stage's dword (`leonida_shader::emit::USER_QUAD_MASK`).
    quad_bits: u32,
    /// The draw being prepared is an empty one ([`State::binds_ahead`]).
    ahead: bool,
    /// The first draw with a program that runs alone on the card (`crate::firstalone`).
    pub(crate) alone: crate::firstalone::Recording,
    /// Diagnostics: a quad sample mask not all enabled was set and no draw has
    /// used it yet.
    #[cfg(feature = "diagnostics")]
    quad_unused: bool,
    /// Diagnostics: the unordered access views bound in the host list
    /// ([`State::note_views`]).
    #[cfg(feature = "diagnostics")]
    views: Views,
    /// What the host list has: pipeline, root signature, heaps.
    host_pipeline: usize,
    /// Graphics, compute.
    host_roots: [usize; 2],
    /// The root arguments the host list has under those root signatures.
    sent: Sent,
    host_heaps: [usize; 2],
    /// The host list ([`HostList::id`]) and the view heap's table (its GPU
    /// address) that [`State::heap_buffers`] and [`State::view_shifts`] last
    /// asked the list about: a bind of the same takes no lock of the list's.
    /// Cached `(list_id, heaps, gpu)` for `heap_buffers` ([0]) and `view_shifts` ([1]).
    heap_tables: [(u64, [usize; 2], u64); 2],
    /// The dynamic slots the list holds: host heap's number, first, count;
    /// given back when the list has run, is reset or released.
    dynamic: Vec<(u64, u32, u32)>,
    /// The host resources of the views made at single slots of the list's
    /// own that its tables' lists name (views not staged, unsigned twins):
    /// held until the list has run.
    held: Vec<HeldResource>,
    /// The buffers of raw views `held` has lately (`LEONIDA_RAW_VIEW_HOLD`).
    held_raw_bufs: rawviews::HeldRawBufs,
    /// The state's place in the order of lists
    /// (`crate::descriptor::stage::Live`): live from its first bind of
    /// tables through lists until the list has run or is reset, so the
    /// staged slots its lists name stay what they show meanwhile, with
    /// nothing held for them.
    live: crate::descriptor::stage::Live,
    /// The staged slots the host list's tables named and made readable
    /// ([`Seen`]).
    seen: Seen,
    /// The staged slots of the records the list's tables named lately
    /// (`LEONIDA_STAGED_MEMO`).
    staged_memo: StagedMemo,
    /// The lists of transient tables bound lately, by their records
    /// (`LEONIDA_TRANSIENT_TABLES`).
    transient_tables: TransientTableCache,
    /// Root UAVs bound as one-view tables in this list: (title heap, title
    /// address; 0 for none, 0) → dynamic slot, and the host copy the slot
    /// shows: later draws of the list bring that one up to date, whatever
    /// copy the address would find by then (`shadow.rs` `tails`).
    root_uav_slots: crate::host::FastMap<(usize, u64, u64), RootSlot>,
    /// Graphics, compute: by root parameter, the view table the title bound
    /// there last, what describes it, and the list of a transient one
    /// ([`SlotTable`]).
    table_slots: [Vec<SlotTable>; 2],
    /// The lists of the title's persistent tables, by the table's index in
    /// its array (`crate::tablefill`): a persistent table is bound again
    /// at whatever slot with no fill, and its list stands while nothing
    /// wrote into it.
    persistent: crate::host::FastMap<u32, Box<Built>>,
    /// Recycled [`Built`] allocations for [`State::persistent`], capped so
    /// idle lists do not retain per-table scratch buffers indefinitely.
    built_pool: Vec<Box<Built>>,
    /// What stands in a list's place while [`State::stand`] has it: a list
    /// is taken out and put back by its pointer, at every bind of a table.
    lent: Option<Box<Built>>,
    /// Single dynamic slots the list took and has not used yet, and the
    /// title heap they are of.
    singles: (usize, Vec<u32>),
    /// The raw view of each scratch chunk that holds lists, by the title
    /// heap and the chunk's buffer: its dynamic slot; under chunk 0, the
    /// slot that reads zeros for null constant views
    /// ([`State::null_constants`]).
    list_views: crate::host::FastMap<(usize, usize), u32>,
    /// The card's address of each such chunk, and of the constants at each single slot made a raw
    /// view of them, with the bytes from there to their buffer's end.
    chunk_gpus: crate::host::FastMap<usize, u64>,
    constant_places: crate::host::FastMap<u32, (u64, u64, u64)>,
    /// What [`leonida_shader::emit::USER_CONSTANT_ROWS`] reads in the stage being bound.
    constant_rows: u32,
    /// With `LEONIDA_PACKED_SHIFTS_CHECK`, the slots the lists written name ([`shiftcheck`]).
    shifts_written: shiftcheck::Written,
    /// With `LEONIDA_LIST_BYTE_VIEWS`, the list's views of the fed heap's
    /// bytes ([`State::view_entry`]): per view heap and record words, the
    /// single slot. They go with the singles ([`State::single`]).
    byte_views: crate::host::FastMap<(usize, (u32, u32)), u32>,
    /// With `LEONIDA_TABLE_RAW_CACHE`, the list's raw views of its tables'
    /// constants: per view heap, buffer, byte offset and length, the single
    /// slot. They go with the singles too.
    table_const_raw_srv: crate::host::FastMap<(usize, usize, u64, u64), u32>,
    /// The views of tables' entries the list made at single slots
    /// ([`Own::View`]): per view heap and slot, the count of changes
    /// (`stage::seq`) each stands under ([`State::single_stands`]). They go
    /// with the singles too.
    single_stamps: crate::host::FastMap<(usize, u32), u64>,
    /// With `LEONIDA_TABLE_CONSTANTS_ONCE`, the scratch places of the list's
    /// tables' constants already filled, while no title write moved on in
    /// its order ([`constonce`]).
    constants_once: constonce::ConstantsOnce,
    /// The list's copies of constants with zeros behind them, for stages
    /// that read past their end ([`constend`]).
    constants_ended: constonce::Places<constend::Ended>,
    /// The host addresses of the list's copies of constants a replacement
    /// reads through root views ([`State::promoted_constants`]).
    constants_promoted: constonce::Places<()>,
    /// The bytes [`State::list_entry`] notes for constants it named in the
    /// heap view ([`constend::noted`]), taken by its caller.
    in_place_bytes: u32,
    /// The shadows' chains of the list, where they may go raw (`crate::raw_shadows`).
    raw_chains: crate::raw_shadows::Chains,
    /// With the lamps' shadow maps left out: the one that is the target now was cleared since the title set it
    /// ([`State::into_a_lamps_map`]).
    lamps_lit: bool,
    /// The list ran and its dynamic slots were given back.
    tables_gone: bool,
    /// The blocks the list handed out to the title (`list.rs`,
    /// `allocate_upload`) since its reset.
    upload_blocks: Vec<UploadBlock>,
    /// The host lists the recording was continued on (cuts at waits).
    part: u64,
    /// Vectors a bind fills and empties again ([`Scratch`]).
    scratch: Scratch,
    /// Host copies the list's draws found by address ([`Memo`]).
    memo: Memo,
    /// What the host list's vertex buffers and its index buffer were recorded
    /// from ([`InputKey`]); none: the next draw that reads them records them.
    input_vertex: Option<InputKey>,
    input_index: Option<InputKey>,
    /// The host copies those recordings named (whether the index buffer's,
    /// the copy, the address and bytes asked): a draw that records nothing
    /// again still notes its use of each ([`crate::shadow::Shadow::used_by`]).
    input_copies: Vec<(bool, std::sync::Arc<crate::shadow::Shadow>, u64, u64)>,
    /// True only right after [`State::clear_for_recycle`], so [`State::reset`]
    /// on an untouched spare state can skip a redundant [`State::clear`].
    recycled_clean: bool,
    /// The host list ([`HostList::id`]) whose distant windows wait for their culling already
    /// (`crate::barriers::Wait::FarWindows`), with no dispatch recorded into it since; 0: none.
    far_windows_wait: u64,
    /// The last [`State::bind`] that failed did so for want of a ray tracing structure (`crate::rt`).
    unbound_for_rays: bool,
    /// Holds nothing but what a closed list's submission rests on
    /// ([`State::leaves_to`]): no list is recorded into it.
    bare: bool,
}

/// What a recording of the vertex buffers or the index buffer on a host list
/// rests on, beside the title's own set calls (which empty the note): the
/// list and its refreshes ([`HostList::refresh_key`]: another host list has
/// nothing set, and after the list's refreshes were emptied each copy is
/// asked again), the count of changes and the frame the host copies were
/// found at (as [`Memo`] keeps its answers), and the pipeline's vertex slots
/// (0 for the index buffer).
type InputKey = ((u64, u64), u64, u64, u32);

/// The host resource of a view made at a single slot of a list's own
/// ([`State::held`]).
struct HeldResource(#[allow(dead_code)] ID3D12Resource);
// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for HeldResource {}

/// The repeat check found a skipped push of `what` (at `at`, under the
/// note `note`) missing: counted, the first 16 said.
#[cfg(feature = "diagnostics")]
fn repeat_differs(what: &str, at: u64, note: u64) {
    use crate::descriptor::host::drawstat;
    drawstat::add(drawstat::REPEAT_DIFFERENT, 1);
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < 16 {
        tracing::warn!(
            at = format_args!("{at:#x}"),
            note,
            "bind path check: {what} was skipped as a repeat but its list does not have it (the first 16 are said)"
        );
    }
}

/// Who asks the bind path for a host copy by address, for the counts
/// (`drawstat::FINDS` + this, but for the last).
#[derive(Clone, Copy)]
enum Asker {
    Vertex,
    Index,
    RootCbv,
    ViewBias,
    Constants,
    Indirect,
    /// A buffer view of a table, resolved by `buffer_copy` (one or two
    /// finds).
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    TableView,
    /// Counted apart (`drawstat::FIND_ROOT_SRV`).
    RootSrv,
}

impl Asker {
    #[cfg(feature = "diagnostics")]
    fn words(self) -> &'static str {
        match self {
            Asker::Vertex => "a vertex buffer",
            Asker::Index => "an index buffer",
            Asker::RootCbv => "a root constant view",
            Asker::RootSrv => "a root shader resource view",
            Asker::ViewBias => "a root view's bias",
            Asker::Constants => "a table's constant view",
            Asker::Indirect => "indirect arguments or count",
            Asker::TableView => "a table's buffer view",
        }
    }
}

/// Slots of a [`Memo`].
const MEMO_SLOTS: usize = 64;

/// The host copies `crate::shadow::find` gave a list's draws, by (address,
/// length), one per slot by a hash of the two (a later answer takes the
/// slot); bytes of the fed heap are answered ahead of it ([`Memo::find`]). An answer stands while no change was told
/// (`crate::descriptor::stage::seq`: every change of what `find` answers
/// for an address is told, `crate::shadow`), in the frame it was given in.
/// When the count moves, the answers the changes meet go
/// ([`Memo::go_through`]; all of them with `LEONIDA_KEPT_ANSWERS=4`); all go
/// when the frame changes (at the next ask), and
/// when the list's tables are done or its state cleared: it holds copies no
/// longer than the list's own refreshes do, and never keeps a window of
/// memory outside buffers from being let go once its list has run
/// (`crate::shadow::let_go_idle` lets one go only when nothing else holds
/// it).
#[derive(Default)]
struct Memo {
    slots: Vec<Option<(u64, u64, std::sync::Arc<crate::shadow::Shadow>)>>,
    /// Slots that hold an answer.
    filled: usize,
    /// The count of changes and the frame the answers were given at.
    seq: u64,
    frame: u64,
    /// The count the changes are found by, up to which they were gone
    /// through.
    told: u64,
}

impl Memo {
    /// The count of changes moved: the answers one of them meets go. An ask
    /// `[a, b)` that no change meets finds the buffer it found: only one that
    /// holds all of it can take that one's place, and comes with its whole
    /// range told (`crate::answers`).
    fn go_through(&mut self) {
        use crate::answers::Changes;
        let told = crate::descriptor::stage::Told;
        let upto = told.seq();
        if self.filled > 0 {
            let (slots, filled) = (&mut self.slots, &mut self.filled);
            let all = !crate::perf_flags::kept_as_before()
                && told.each(self.told, upto, |start, end| {
                    for slot in slots.iter_mut() {
                        if slot.as_ref().is_some_and(|&(a, len, _)| a < end && start < a.saturating_add(len.max(1))) {
                            *slot = None;
                            *filled -= 1;
                        }
                    }
                });
            if !all {
                self.clear();
            }
        }
        self.told = upto;
    }

    fn clear(&mut self) {
        if self.filled > 0 {
            self.slots.iter_mut().for_each(|s| *s = None);
            self.filled = 0;
        }
    }

    /// The copy `crate::shadow::find(address, len)` gives now: kept, or
    /// found and kept. Lent, not counted: every recording thread asks for the
    /// fed heap's one copy at each constant view and each root view of the
    /// title's per-frame memory, tens of thousands of times a frame, and a
    /// reference taken and let go each time is a line of memory they pass
    /// between them (where a table's constants lie took 26 ns alone, 280 on four
    /// threads and 540 on eight; 13, 21 and 24 lent).
    /// Who keeps a copy past this counts it. (Lending from a memo of a list's
    /// is a GPL-3.0 port's, see docs/credits.md.)
    #[track_caller]
    fn find(&mut self, address: u64, len: u64, asker: Asker) -> Option<&std::sync::Arc<crate::shadow::Shadow>> {
        #[cfg(feature = "diagnostics")]
        use crate::descriptor::host::drawstat;
        #[cfg(not(feature = "diagnostics"))]
        let _ = asker;
        // Bytes of the fed heap: its one copy, which every title buffer in
        // the heap answers with and no change replaces
        // (`crate::descriptor::host::fed_bytes`): no lookup, nothing kept.
        if let Some(fed) = crate::heapfeed::copy_holding(address, len) {
            #[cfg(feature = "diagnostics")]
            {
                drawstat::add(drawstat::RESOLVED_FED, 1);
                let stamp = crate::descriptor::stage::memory_seq();
                let fresh = crate::shadow::find(address, len);
                resolved_check::compare(
                    asker.words(),
                    "the fed heap",
                    address,
                    len,
                    stamp,
                    None,
                    Some((fed, address, len)),
                    fresh.as_ref().map(|f| (f, address, len)),
                );
            }
            return Some(fed);
        }
        // Before the find: a change it does not see moves the count after.
        let seq = crate::descriptor::stage::memory_seq();
        let frame = crate::frame::current();
        if frame != self.frame {
            self.clear();
        }
        if seq != self.seq || frame != self.frame {
            self.go_through();
            self.seq = seq;
            self.frame = frame;
        }
        if self.slots.is_empty() {
            self.slots.resize_with(MEMO_SLOTS, || None);
        }
        let h = (address ^ address >> 17 ^ len.rotate_left(29)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let i = (h >> 58) as usize % MEMO_SLOTS;
        if self.slots[i].as_ref().is_some_and(|&(a, l, _)| a == address && l == len) {
            let shadow = self.slots[i].as_ref().map(|(_, _, shadow)| shadow)?;
            #[cfg(feature = "diagnostics")]
            {
                drawstat::add(drawstat::RESOLVED_MEMO, 1);
                let fresh = crate::shadow::find(address, len);
                resolved_check::compare(
                    asker.words(),
                    "the draw state's memo",
                    address,
                    len,
                    self.seq,
                    None,
                    Some((shadow, address, len)),
                    fresh.as_ref().map(|f| (f, address, len)),
                );
            }
            shadow.used_again();
            crate::shadow::count_ask(crate::shadow::Answered::Memo);
            return Some(shadow);
        }
        crate::shadow::count_ask(crate::shadow::Answered::MemoPassed);
        #[cfg(feature = "diagnostics")]
        drawstat::add(
            match asker {
                Asker::RootSrv => drawstat::FIND_ROOT_SRV,
                asker => drawstat::FINDS + asker as usize,
            },
            1,
        );
        let shadow = crate::shadow::find(address, len)?;
        if self.slots[i].is_none() {
            self.filled += 1;
        }
        let (_, _, shadow) = self.slots[i].insert((address, len, shadow));
        Some(shadow)
    }
}

/// Diagnostics builds: every kept answer
/// used is compared with the one found now; differences counted, the first
/// few said.
#[cfg(feature = "diagnostics")]
mod resolved_check {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use crate::descriptor::host::drawstat;
    use crate::shadow::Shadow;

    /// A kept answer (`kept`: copy, address, bytes) against the one found
    /// now (`fresh`), for `asker`, kept by `cache` with the count of
    /// changes at `stamp`: a memo's (`range` none: any change since empties
    /// it), or a staged view's, the count up to which no change told met
    /// its `range`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compare(
        asker: &str,
        cache: &str,
        address: u64,
        len: u64,
        stamp: u64,
        range: Option<(u64, u64)>,
        kept: Option<(&Arc<Shadow>, u64, u64)>,
        fresh: Option<(&Arc<Shadow>, u64, u64)>,
    ) {
        drawstat::add(drawstat::CHECK_COMPARED, 1);
        let same = match (kept, fresh) {
            (Some(k), Some(f)) => Arc::ptr_eq(k.0, f.0) && k.1 == f.1 && k.2 == f.2,
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        // A change told since the stamp that could account for it: the
        // kept answer may be one a change on another thread replaced
        // meanwhile. None: a change of the answer was not told (the
        // premise of the kept answers).
        let now = if range.is_some() { crate::descriptor::stage::seq() } else { crate::descriptor::stage::memory_seq() };
        let told = match range {
            Some(range) => crate::descriptor::stage::met_since(stamp, range),
            None => now != stamp,
        };
        drawstat::add(if told { drawstat::CHECK_DIFFERENT_TOLD } else { drawstat::CHECK_DIFFERENT }, 1);
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Relaxed) < 16 {
            let copy = |c: Option<(&Arc<Shadow>, u64, u64)>| match c {
                Some((s, a, l)) => {
                    let (start, bytes) = s.span();
                    format!("copy {} of {start:#x}+{bytes:#x} ({}), read {a:#x}+{l:#x}", s.id(), s.placement())
                }
                None => "none".into(),
            };
            tracing::warn!(
                address = format_args!("{address:#x}"),
                len,
                stamp,
                now,
                told,
                "bind path check: {cache} kept for {asker} another host copy than a find gives now: kept {}, found {} \
                 (the first 16 are said)",
                copy(kept),
                copy(fresh),
            );
        }
    }
}

/// The temporaries of a bind, kept with the list's state so that a bind
/// allocates none (a run's profile: heap allocation 6% of the recording
/// threads' samples). Each is emptied where it is filled; what one holds
/// between binds is never read.
#[derive(Default)]
struct Scratch {
    /// A stage's user-data dwords ([`State::bind`]).
    values: Vec<u32>,
    /// The tables' user-data dwords of a stage that reads its tables
    /// through lists, by root parameter ([`State::table_lists`]).
    made: Vec<(u8, u32)>,
    /// [`State::memory_ready`]: the root views' addresses and the root
    /// constants.
    addresses: Vec<u64>,
    constants: Vec<u32>,
    /// [`State::set_targets`]: the host's render target views.
    rtvs: Vec<D3D12_CPU_DESCRIPTOR_HANDLE>,
    /// [`State::table_lists`]: the words of the stage's own lists, where
    /// the stage reads each table's list, and the entries one table
    /// selects.
    words: Vec<u32>,
    starts: Vec<Placed>,
    selected: Vec<u32>,
    /// [`State::table_lists`]: the root constant buffers of a stage that reads its tables' lists,
    /// and constants they name, so: by our root parameter, their address.
    roots: Vec<(u32, u64)>,
    /// [`State::stand`]: the records of a table's entries, read together.
    records: Vec<[u64; 4]>,
}

impl Scratch {
    fn clear(&mut self) {
        use crate::host::Reuse;
        let Scratch { values, made, addresses, constants, rtvs, words, starts, selected, roots, records } = self;
        values.reuse();
        made.reuse();
        addresses.reuse();
        constants.reuse();
        rtvs.reuse();
        words.reuse();
        starts.reuse();
        selected.reuse();
        roots.reuse();
        records.reuse();
    }
}

/// Memory the list handed out for the CPU to write and the GPU to read at
/// the same address, the list's until its reset: ours, from our heap, not
/// title memory. A root view bound inside it shows the block's bytes as
/// they are when the list is submitted, in the host list's upload memory;
/// no copy of title memory is made for it.
struct UploadBlock {
    start: u64,
    len: u64,
    /// The block's bytes in the host list's upload memory: the buffer, the
    /// offset there and the host GPU address. Made at the first bind, and
    /// again after a cut (the part before keeps its own memory).
    copy: Option<(ID3D12Resource, u64, u64)>,
}

/// Root views bound inside a list's upload block, and their bytes, since
/// the last report.
#[cfg(feature = "diagnostics")]
static UPLOAD_VIEWS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

impl Drop for State {
    fn drop(&mut self) {
        for &(heap, first, n) in &self.dynamic {
            crate::descriptor::release_dynamic(heap, first, n);
        }
    }
}

/// Whether a list's state is read when the list goes to the card: then it stays
/// with the list (`crate::list::rooms`).
pub(crate) fn state_read_when_sent() -> bool {
    shiftcheck::on()
}

impl State {
    /// The list goes to the card, its state with it (`LEONIDA_PACKED_SHIFTS_CHECK`: [`shiftcheck`]).
    #[inline]
    pub(crate) fn submitted(&mut self) {
        if shiftcheck::on() {
            self.shifts_written.sent();
        }
    }

    /// The list's submission has run (submissions are waited for): the
    /// dynamic slots its lists and root views took, and what those slots
    /// show, are given back, not kept until the title resets the list.
    /// shortcut: a list the title runs a second time without a reset then
    /// reads slots others may have taken (logged once).
    pub(crate) fn tables_done(&mut self) {
        self.mark_used();
        self.transient_tables.invalidate();
        self.memo.clear();
        self.input_vertex = None;
        self.input_index = None;
        self.input_copies.clear();
        // (While they are the lists'.)
        if shiftcheck::on() {
            self.shifts_written.sent();
            self.shifts_written.done();
        }
        // The staged slots its lists named may be given back.
        self.live.end();
        if self.tables_gone && self.dynamic.is_empty() {
            return;
        }
        if self.tables_gone {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!("descriptor tables: a list ran again after they were given back"));
        }
        for (heap, first, n) in self.dynamic.drain(..) {
            crate::descriptor::release_dynamic(heap, first, n);
        }
        self.held.clear();
        self.held_raw_bufs = Default::default();
        self.root_uav_slots.clear();
        // The lists name the slots given back: built again at their next
        // bind (the tables stay described).
        self.table_slots.iter_mut().flatten().for_each(SlotTable::reuse);
        for (_, mut b) in self.persistent.drain() {
            b.reuse();
            if self.built_pool.len() < BUILT_POOL_MOST {
                self.built_pool.push(b);
            }
        }
        crate::host::Reuse::reuse(&mut self.persistent);
        self.singles.1.clear();
        self.list_views.clear();
        self.chunk_gpus.clear();
        self.constant_places.clear();
        self.byte_views.clear();
        self.table_const_raw_srv.clear();
        self.single_stamps.clear();
        self.constants_once.clear();
        self.constants_ended.clear();
        self.constants_promoted.clear();
        self.target_cache.clear();
        self.tables_gone = true;
    }
}

/// A table slot index. `tablefill::INDEX` is the complete index field in
/// an entry, so the byte-slot lists need no wider integer.
type TableSlot = u16;
const _: () = assert!(crate::tablefill::INDEX <= TableSlot::MAX as u32);

/// A view table's list of host view slots ([`State::table_lists`]): a word
/// per slot of the table, the slot its entry's record names
/// ([`State::list_entry`]) for an entry its layout names and the null slot
/// for one it does not (the title does not write such a slot: it holds the
/// page's earlier bytes). Built once at the first draw or dispatch
/// that reads the table, from its description (`crate::tablefill`): a
/// transient table is not written after its fill, so a later bind finds
/// the list where it lies and reads nothing of the table.
///
/// The list stands in the part of the title's list it was built in
/// ([`State::replay`]), in the host list it was built for (its words lie in
/// that list's scratch memory and name the slots it holds), while the state
/// is live as it was then ([`State::live`]: the staged slots it names stay
/// what they show), for the view heap it names slots
/// of, and for a persistent table while nothing wrote into the table
/// (`crate::tablefill::writes`); otherwise it is built again.
///
/// The list's words are the table's: every stage that reads the table reads
/// them (or its own copy of them with some entries replaced,
/// [`State::stage_lists`]). Making an entry's memory readable is the
/// reading stage's work, done for the entries that stage names or selects
/// and no others (a table holds views its stages do not all read, and a
/// view with no steady answer is made readable at every use); an entry
/// named by its bytes' place has the list's read of the fed heap noted at
/// the build, whoever reads it ([`bytes_word`]). So each entry keeps whether that work is
/// owed ([`OWED`]): not done yet, or done with no steady answer (`readable`:
/// unordered access through a copy whose writes do not stay, a view the
/// title placed, a depth texture, unordered access to a texture), and how
/// long the work done stands ([`Lasts`], at [`LASTS_SHIFT`]). A bind does
/// it for the owed entries its stage reads, through the entry's view with
/// nothing taken ([`State::read_entry`]), and reads nothing else; with no
/// entry owed (`owed`), it reads no entry at all. Which those are it finds
/// without a look at the table's other entries: the owed entries are bits
/// by slot (`owing`), and so are the entries a stage names
/// (`TablePlan::named_bits`).
///
/// What undoes that work is an event of the host list, told by the counts
/// the state keeps: the list's bits of buffer views or of texture views
/// emptied ([`Seen`]), after which the work of the entries that lasts
/// until then ([`Lasts::Counts`]) is owed again; a write lock on a buffer
/// object opened, after which the work of the entries of buffer objects'
/// copies is ([`Lasts::Opening`]); and a staged view's slot that may have
/// moved (`stage::moved`), after which the entries are taken again by the
/// function that built them. An entry whose copy's card buffer is the
/// layer's ([`Lasts::List`]) owes nothing more while the list stands: the
/// host list holds the copy, which is all it needs of it.
///
/// A transient table is filled anew for nearly every draw, and most of a
/// fill's records are those of the fill before at the same root slot (the
/// title's flush fills a table whole when one of its slots was bound). So
/// where the list of the fill before would stand but for the new fill, the
/// new list is built from it ([`State::stand`]): an entry whose record's
/// 32 bytes are the ones its word was found from keeps its word, its owed
/// work and how long that lasts, exactly as in a list that stands. The
/// others are found as a build finds them; so is a constant view whose
/// place holds bytes taken when it was made (a copy on the card, scratch
/// memory): only constants the card reads in place are carried, since a
/// fill is at another point of the list than the fill before. A single
/// slot of the list's own is taken again for the same record, as at a walk
/// again. A list no word of which changed keeps its place too.
#[derive(Default)]
struct Built {
    /// It holds a list.
    made: bool,
    /// Where it stands: the part of the title's list, the host list
    /// ([`HostList::id`]), the state's serial in the order of lists
    /// ([`State::live`]), the view heap (`heap_key`), the persistent
    /// table's writes (else 0).
    part: u64,
    list: u64,
    live: u64,
    heap: usize,
    writes: u64,
    /// The counts its entries' words and work stand under.
    counts: Counts,
    /// The table's size in slots.
    count: u32,
    /// The entries its layout names, each its index in the table, its class
    /// (`crate::tablefill::CLASS_SHIFT`), how long its work done stands
    /// ([`Lasts`], at [`LASTS_SHIFT`]), whether its work is owed again at
    /// its next use ([`OWED`]) and what its word is ([`Own`], at
    /// [`OWN_SHIFT`]).
    entries: Vec<u32>,
    /// How many of `entries` are [`OWED`], and which, a bit by the entry's
    /// slot of the table.
    owed: u32,
    owing: Vec<u64>,
    /// By slot of the table, its entry's place in `entries` plus one (0: the
    /// layout names none there).
    at: Vec<u16>,
    /// The list: a word per slot, at least one.
    words: Vec<u32>,
    /// By slot of the table, the bytes of the constants its word names in
    /// the heap view, where a stage that reads past them can be given a copy
    /// with zeros behind ([`constend::noted`]); 0 elsewhere.
    sizes: Vec<u32>,
    /// The slots whose word names bytes of the fed heap by their place
    /// ([`bytes_word`]): a stage whose program takes one as a slot alone
    /// reads a view of them at it, in a list of its own
    /// ([`State::stage_lists`]).
    bytes: Vec<TableSlot>,
    /// Where its words lie: the scratch chunk (its buffer, as a number; 0:
    /// not written) and the byte offset there.
    chunk: usize,
    offset: u64,
    /// The same for the words without the shifts of raw views, as the stages
    /// of a program with a replacement take them
    /// (`crate::pipeline::host::Plan::plain_words`): written at the first
    /// bind of one, so a list that no such stage reads is written once.
    plain: (usize, u64),
    /// A transient table's, for a build from the list of the fill before
    /// at this root slot ([`State::stand`]): whether a list stood here when
    /// the fill now bound was bound ([`State::set_table`]), the layout the
    /// list was built from, and by entry the 32 bytes of the record its
    /// word was found from (none past the heap's end).
    prior: bool,
    layout: u64,
    records: Vec<Option<[u64; 4]>>,
    /// The entries and the bytes' slots of the list before, while a build
    /// reads them (kept for their room).
    before: Vec<u32>,
    before_bytes: Vec<TableSlot>,
    /// During the bind that built the list from the list before: the
    /// entries the build found anew, a bit by the entry's slot of the table
    /// (their work was done by the build; the carried ones' is owed work).
    found: Vec<u64>,
    /// While a phase's work is counted (`crate::phasework`): the slots a stage bound with the list reads, a bit
    /// each; empty where none was noted.
    readers: Vec<u64>,
}

impl Built {
    /// Where its words lie in the form a stage takes ([`write_words`]'s
    /// `plain`): chunk 0 where they are not written so.
    fn lies(&self, plain: bool) -> (usize, u64) {
        if plain { self.plain } else { (self.chunk, self.offset) }
    }

    /// Its words, as they are, lie at `at` in the form `plain`.
    fn copied(&mut self, plain: bool, at: (usize, u64)) {
        if plain {
            self.plain = at;
        } else {
            (self.chunk, self.offset) = at;
        }
    }

    /// Its words are other ones, written at `at` in the form `plain` and
    /// nowhere in the other.
    fn written(&mut self, plain: bool, at: (usize, u64)) {
        (self.chunk, self.offset, self.plain) = (0, 0, (0, 0));
        self.copied(plain, at);
    }
}

/// The counts a list's entries were walked under ([`Built`]):
/// `stage::moved`, and [`Seen`]'s of the bits of buffer views, of texture
/// views and of buffer objects' views emptied.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    moved: u64,
    buffers: u64,
    textures: u64,
    objects: u64,
}

/// The entries of a table a stage reads: those it names (`TablePlan::named`,
/// by entry, and as bits) and those a bind selects beside them (by a root
/// constant, or moved halves through), in order.
#[derive(Clone, Copy)]
struct Reads<'a> {
    named: &'a [Option<ResourceType>],
    bits: &'a [u64],
    picks: &'a [u32],
    /// The stage, or another of its pipeline, reads the list through a root constant buffer: a new
    /// one lies on 256 bytes.
    rooted: bool,
    /// It takes a new one's words without the shifts of raw views ([`write_words`]).
    plain: bool,
}

impl Reads<'_> {
    fn names(&self, k: u32) -> bool {
        self.named.get(k as usize).is_some_and(Option::is_some)
    }

    fn has(&self, k: u32) -> bool {
        self.names(k) || self.picks.binary_search(&k).is_ok()
    }
}

/// The view table a root parameter has, as the title last bound it there:
/// its address, what describes it, and its list if it is a transient table
/// (a persistent table's is the state's, [`State::persistent`]).
#[derive(Default)]
struct SlotTable {
    table: u64,
    described: Described,
    built: Box<Built>,
    /// The lists of the last tables of other layouts bound here
    /// ([`SlotTable::turn_to`]), one of a layout at most.
    others: Vec<Box<Built>>,
    /// By place in `others`, the layout of the list there; 0 where none stands: what is looked for is
    /// found without a look at each.
    layouts: [u64; crate::perf_flags::LAYOUTS_MOST],
    /// The place in `others` whose list goes next.
    turn: usize,
    /// For the counts of a phase's work (`crate::phasework`): the layouts bound here in this list, the
    /// last first ([`SlotTable::look_back`]).
    past: Vec<u64>,
}

/// Max capacity kept per vector inside a [`Built`] across list resets.
const BUILT_KEEP_BYTES: usize = 4 << 10;
/// Max recycled [`Built`] boxes kept per idle [`State`].
const BUILT_POOL_MOST: usize = 8;

fn reuse_built_vec<T>(v: &mut Vec<T>) {
    if v.capacity().saturating_mul(std::mem::size_of::<T>()) > BUILT_KEEP_BYTES {
        *v = Vec::new();
    } else {
        v.clear();
    }
}

impl Built {
    /// Empties the built list and drops oversized per-vector capacities so
    /// idle command lists do not retain megabytes of descriptor-table scratch.
    fn reuse(&mut self) {
        self.unread();
        self.made = false;
        self.prior = false;
        self.owed = 0;
        reuse_built_vec(&mut self.entries);
        reuse_built_vec(&mut self.owing);
        reuse_built_vec(&mut self.at);
        reuse_built_vec(&mut self.words);
        reuse_built_vec(&mut self.sizes);
        reuse_built_vec(&mut self.bytes);
        reuse_built_vec(&mut self.records);
        reuse_built_vec(&mut self.before);
        reuse_built_vec(&mut self.before_bytes);
        reuse_built_vec(&mut self.found);
    }
}

impl Built {
    /// For the counts of a phase's work: a stage that reads `reads` is bound with the list, built `anew` for it.
    #[cold]
    fn read_by(&mut self, anew: bool, reads: &Reads<'_>) {
        if anew {
            self.unread();
        }
        let most = reads.picks.last().map_or(0, |&k| k as usize / 64 + 1);
        self.readers.resize(self.readers.len().max(reads.bits.len()).max(most).max(1), 0);
        self.readers.iter_mut().zip(reads.bits).for_each(|(all, bits)| *all |= bits);
        for &k in reads.picks {
            self.readers[k as usize / 64] |= 1 << (k % 64);
        }
    }

    /// The list goes: its entries that no stage noted ([`Built::read_by`]) reads are counted.
    fn unread(&mut self) {
        if self.readers.is_empty() {
            return;
        }
        let read = |e: &&u32| {
            let k = **e & crate::tablefill::INDEX;
            self.readers.get(k as usize / 64).is_some_and(|w| w & 1 << (k % 64) != 0)
        };
        let unread = self.entries.len() - self.entries.iter().filter(read).count();
        crate::phasework::count(crate::phasework::Count::Unread, unread as u32);
        self.readers.clear();
    }
}

impl SlotTable {
    fn forget(&mut self) {
        self.table = 0;
        self.described = Described::None;
        self.reuse();
    }

    /// Its lists are emptied, their room kept ([`Built::reuse`]).
    fn reuse(&mut self) {
        self.built.reuse();
        self.others.iter_mut().for_each(|b| b.reuse());
        self.layouts = Default::default();
        self.past.clear();
    }

    /// Counts how far back a table of `layout` was bound here last, where its list was not `kept`.
    #[cold]
    fn look_back(&mut self, layout: u64, kept: bool) {
        use crate::phasework::Count;
        const MOST: usize = 32;
        let back = self.past.iter().position(|&l| l == layout);
        if !kept {
            match back {
                Some(0..=3) => {}
                Some(4..=7) => crate::phasework::count(Count::LayoutTo7, 1),
                Some(8..=15) => crate::phasework::count(Count::LayoutTo15, 1),
                Some(_) => crate::phasework::count(Count::LayoutTo31, 1),
                None => crate::phasework::count(Count::LayoutNew, 1),
            }
        }
        match back {
            Some(at) => self.past[..=at].rotate_right(1),
            None => {
                self.past.truncate(MOST - 1);
                self.past.insert(0, layout);
            }
        }
    }

    /// A new table of `layout` was filled and is bound here: `built` becomes
    /// the list of the last table of that layout, if it is kept, for the new
    /// one's to be built from ([`State::stand`]); the list that was there is
    /// kept beside it if it stood. The title's draws go back and forth between
    /// two or three layouts at a root slot, and a list built from one of
    /// another layout takes nothing of it: every second table of the lighting
    /// was built whole. What a list is taken over under does not ask that it
    /// is of the fill just before: the same part of the title's list, host
    /// list, live serial and heap, no staged slot moved since, and by entry
    /// the same 32 bytes of record; what its counts say was emptied since is
    /// owed again. `most` lists are kept beside `built`. Whether another list took its place.
    fn turn_to(&mut self, layout: u64, most: usize) -> bool {
        if self.built.made && self.built.layout == layout {
            return false;
        }
        // (A list that was built names its layout, never 0: `State::stand`.)
        let left = if self.built.made { self.built.layout } else { 0 };
        let here = self.others.len();
        if layout != 0
            && let Some(at) = self.layouts[..here].iter().position(|&l| l == layout)
        {
            std::mem::swap(&mut self.built, &mut self.others[at]);
            self.layouts[at] = left;
            return true;
        }
        if left != 0 {
            // (A list bound and never read is not one: its place is taken.)
            let place = match self.layouts[..here].iter().position(|&l| l == 0) {
                Some(free) => free,
                None if here < most => {
                    self.others.push(Box::default());
                    here
                }
                None => {
                    self.turn = (self.turn + 1) % most;
                    self.turn
                }
            };
            std::mem::swap(&mut self.built, &mut self.others[place]);
            self.layouts[place] = left;
            // (What stood in that place is of a layout not asked for.)
            self.built.made = false;
        }
        false
    }
}

/// What an entry's word in a list is, for a walk again of the list
/// ([`State::list_entry`]): a staged view's slot or the null slot, found
/// again at every walk; or the list's own, which stands: a single slot
/// with a view of the entry's record made in it, a single slot with the
/// null view made for a view staging refused, the place of a constant
/// view's constants or of a view's bytes ([`bytes_word`]).
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Own {
    None = 0,
    View = 1,
    Refused = 2,
    Place = 3,
}

const OWN_SHIFT: u32 = 30;
/// In an entry of [`Built::entries`]: making its memory readable is owed at
/// its next read by a stage ([`Built`]).
const OWED: u32 = 1 << 29;
/// In an entry of [`Built::entries`]: where its [`Lasts`] is (two bits).
const LASTS_SHIFT: u32 = 27;

/// How long the work of making an entry's memory readable stands in its
/// list ([`Built`], [`Seen`]): until the list's bits of the view's kind are
/// emptied (a mirrored copy, a texture); until a write
/// lock on a buffer object opens (a buffer object's copy, whose read under
/// an open lock the list must note, `crate::bufobj::opened`); while the
/// list stands (a copy whose card buffer is the layer's, held by the list;
/// a constant view's place; the null slot).
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Lasts {
    Counts = 0,
    Opening = 1,
    List = 2,
}

impl Lasts {
    fn of(entry: u32) -> Lasts {
        match entry >> LASTS_SHIFT & 3 {
            1 => Lasts::Opening,
            2 => Lasts::List,
            _ => Lasts::Counts,
        }
    }
}

impl Own {
    fn of(entry: u32) -> Own {
        match entry >> OWN_SHIFT {
            1 => Own::View,
            2 => Own::Refused,
            3 => Own::Place,
            _ => Own::None,
        }
    }
}

/// Writes a table list's words to `to` as shaders read them: a word that names a slot with the
/// shift of the slot's raw view (`leonida_shader::emit::PACKED_SHIFT_BITS`). The words the lists are
/// kept and compared by have none. A slot a list names shows the view it was made of until the list
/// ends, and a raw view's shift is its title address's (`raw_window`), so it holds as long. `plain`:
/// without the shifts, for a stage of a program with a replacement, whose code takes the word as the
/// slot alone (`crate::pipeline::host::Plan::plain_words`).
///
/// # Safety
///
/// `to` has room for the words, and nothing else writes there.
#[inline]
unsafe fn write_words(host: &crate::descriptor::host::HostHeap, words: &[u32], to: *mut u32, plain: bool) {
    if plain || !leonida_shader::emit::packed_shifts() {
        // SAFETY: the caller's.
        return unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len()) };
    }
    for (i, &word) in words.iter().enumerate() {
        // SAFETY: the caller's.
        unsafe { to.add(i).write(leonida_shader::emit::pack_shift(word, |slot| host.shift_of(slot))) };
    }
}

/// An entry of a list ([`State::list_entry`]): its word, whether its
/// memory's work is owed again at its next use, how long the work done
/// stands, and what the word is.
struct Entry {
    word: u32,
    owed: bool,
    lasts: Lasts,
    own: Own,
}

/// A table's entry as a walk of its list reads it: its record's place, and
/// the record's 32 bytes where they were read already, with the table's
/// others (`LEONIDA_TABLE_READ_BATCH`, `crate::descriptor::read_records_table_batch`).
#[derive(Clone, Copy)]
struct Slot {
    handle: u64,
    words: Option<[u64; 4]>,
}

impl Slot {
    /// `crate::descriptor::staged_record` of it.
    #[inline]
    fn staged(self) -> Option<crate::descriptor::Record> {
        match self.words {
            Some(words) => crate::descriptor::staged_from_words(words),
            None => crate::descriptor::staged_record(self.handle),
        }
    }

    /// `crate::descriptor::view` of it.
    #[inline]
    fn view(self) -> Option<View> {
        match self.words {
            Some(words) => crate::descriptor::view_from_words(words),
            None => crate::descriptor::view(self.handle),
        }
    }
}

/// The records of the entries `entries` of the table at `table`, of which
/// the first `in_heap` slots lie in the heap, read together into `out` in
/// the entries' order (zeros for one past the heap's end).
fn capture_records(table: u64, in_heap: u32, entries: &[u32], out: &mut Vec<[u64; 4]>) {
    use crate::tablefill::INDEX;
    out.clear();
    out.resize(entries.len(), [0; 4]);
    if entries.iter().all(|&e| e & INDEX < in_heap) {
        crate::descriptor::read_records_table_batch(table, entries, INDEX, out);
    } else {
        let handles: Vec<u64> =
            entries.iter().map(|&e| e & INDEX).map(|k| if k < in_heap { table + u64::from(k) * 32 } else { 0 }).collect();
        crate::descriptor::read_records_handles(&handles, out);
    }
}

/// Whether two records are the same 32 bytes, and no empty slot's.
#[inline(always)]
fn records_eq_nonzero(a: &[u64; 4], b: &[u64; 4]) -> bool {
    let diff = (a[0] ^ b[0]) | (a[1] ^ b[1]) | (a[2] ^ b[2]) | (a[3] ^ b[3]);
    (diff == 0) & ((b[0] | b[1] | b[2] | b[3]) != 0)
}

/// Where a table's list is, for [`State::built_mut`]: in the root slot,
/// or the state's for a persistent table.
#[derive(Clone, Copy)]
enum At {
    Slot(u8),
    Persistent(u32),
}

/// Where a stage's bind reads a table's list ([`State::table_lists`]): the
/// root parameter, the list's words (the table's, or the stage's own: the
/// table's with unsigned twins in place, or longer than the table), and
/// where they lie.
struct Placed {
    slot: u8,
    source: Source,
    len: usize,
    chunk: usize,
    offset: u64,
}

#[derive(Clone, Copy)]
enum Source {
    Table(At),
    /// From this word of `Scratch::words` on.
    Own(usize),
}

/// The staged slots (`crate::descriptor::stage::numbered`) a draw state's
/// tables named in its host list, a bit each: named (the state's lists
/// named the slot since it was made live, [`State::live`]), and made
/// readable with nothing left to do at a later use in the list
/// ([`Steady`]). A slot named is the same view, of the same copy, while the
/// state stays live, so the bits are emptied when it is made live again (a
/// new serial); the made-readable bits also at another host list (a
/// reset, a cut). Within the list: the bits of a copy whose card buffer is
/// the layer's (`owned_read`, `owned_write`) stand, as the list holds the
/// copy; those of a buffer object's copy (`object_read`) are emptied when
/// a write lock on an object has opened since (`crate::bufobj::opened`,
/// looked at before a bind's first entry); those of the other buffer
/// views when the list's refreshes are emptied (a title copy,
/// `HostList::refresh_key`); the textures' when a texture of the list goes
/// from another use to one that writes it (`HostList::texture_writes`).
#[derive(Default)]
struct Seen {
    /// The state's serial in the order of lists the bits stand under.
    live: u64,
    list: u64,
    refresh: u64,
    textures: u64,
    /// `crate::bufobj::opened` as last looked at.
    opened: u64,
    named: Bits,
    /// Buffer views ready for a read, for unordered access; texture views
    /// ready for a read.
    read: Bits,
    write: Bits,
    texture: Bits,
    /// Texture views with nothing to make readable at any read in the list
    /// ([`Steady::Kept`]).
    kept_texture: Bits,
    /// Buffer views of a copy whose card buffer is the layer's, held by the
    /// list: ready for a read, for any use (the fed heap's, whose shader
    /// writes stay in it).
    owned_read: Bits,
    owned_write: Bits,
    /// Buffer views of a buffer object's copy ready for a read.
    object_read: Bits,
    /// How often the buffer views' bits (`read`, `write`), the texture
    /// views' (`texture`) and the buffer objects' (`object_read`) were
    /// emptied, each with `named` too: while one stands, every bit of its
    /// kind set since stays set ([`Counts`]).
    buffers_emptied: u64,
    textures_emptied: u64,
    objects_emptied: u64,
}

/// What a later use of a view made readable needs in the same list
/// (`readable`'s answer): nothing until the list's refreshes are emptied, for
/// a read ([`Steady::Read`]) or any use ([`Steady::Any`]: a view of
/// nothing); nothing while the
/// list stands, for a read or (`writes`: the fed heap's) any use
/// ([`Steady::Held`]: a copy whose card buffer is the layer's, which the
/// list holds); nothing until a write lock on a buffer object opens, for a
/// read ([`Steady::Object`]); nothing until a texture of the list is
/// written, for a read ([`Steady::Texture`]); nothing while the list stands,
/// for a read of a placed texture view whose staged view settled what there
/// is to it ([`Steady::Kept`]: no copy of the list's to use or bring up to
/// date).
#[derive(Clone, Copy)]
enum Steady {
    Read,
    Any,
    Held { writes: bool },
    Object,
    Texture,
    Kept,
}

impl Steady {
    fn lasts(self) -> Lasts {
        match self {
            Steady::Read | Steady::Any | Steady::Texture => Lasts::Counts,
            Steady::Held { .. } | Steady::Kept => Lasts::List,
            Steady::Object => Lasts::Opening,
        }
    }
}

impl Seen {
    fn clear(&mut self) {
        (self.live, self.list, self.refresh, self.textures) = (0, 0, 0, 0);
        self.named.clear();
        self.empty_list_bits();
    }

    /// Every made-readable bit, at another host list or serial.
    fn empty_list_bits(&mut self) {
        self.read.clear();
        self.write.clear();
        self.texture.clear();
        self.kept_texture.clear();
        self.owned_read.clear();
        self.owned_write.clear();
        self.object_read.clear();
        self.buffers_emptied += 1;
        self.textures_emptied += 1;
        self.objects_emptied += 1;
    }

    /// Before a bind of `list`'s tables, the state live with serial `live`.
    fn begin(&mut self, list: &HostList, live: u64) {
        if self.live != live {
            self.clear();
            self.live = live;
        }
        let id = list.id();
        if self.list != id {
            self.list = id;
            self.empty_list_bits();
            self.refresh = list.refresh_key().1;
            self.textures = list.texture_writes();
        }
    }

    /// Whether slot `n`'s view was made readable for a use of `kind` in
    /// `list`, with nothing left to do now, and how long that stands;
    /// `texture`: it views a texture.
    #[inline]
    fn ready(&mut self, list: &HostList, n: usize, kind: ResourceType, texture: bool) -> Option<Lasts> {
        self.ready_with(n, kind, texture, |seen| {
            if texture { seen.textures_now(list) } else { seen.refreshes_now(list) }
        })
    }

    /// [`Seen::ready`], the list's counts looked at by `sync`.
    #[inline]
    fn ready_with(
        &mut self,
        n: usize,
        kind: ResourceType,
        texture: bool,
        sync: impl FnOnce(&mut Self),
    ) -> Option<Lasts> {
        if texture {
            if kind == ResourceType::Srv && self.kept_texture.test(n) {
                return Some(Lasts::List);
            }
            (kind == ResourceType::Srv && {
                sync(self);
                self.texture.test(n)
            })
            .then_some(Lasts::Counts)
        } else if kind == ResourceType::Uav {
            if self.owned_write.test(n) {
                return Some(Lasts::List);
            }
            sync(self);
            self.write.test(n).then_some(Lasts::Counts)
        } else {
            if self.owned_read.test(n) {
                return Some(Lasts::List);
            }
            if self.object_read.test(n) {
                return Some(Lasts::Opening);
            }
            sync(self);
            self.read.test(n).then_some(Lasts::Counts)
        }
    }

    /// Slot `n`'s view was made readable in `list`, `steady` so.
    fn made_ready(&mut self, list: &HostList, n: usize, steady: Steady) {
        match steady {
            Steady::Held { writes } => {
                self.owned_read.set(n);
                if writes {
                    self.owned_write.set(n);
                }
            }
            Steady::Object => self.object_read.set(n),
            Steady::Kept => self.kept_texture.set(n),
            Steady::Read | Steady::Any => {
                self.refreshes_now(list);
                self.read.set(n);
                if matches!(steady, Steady::Any) {
                    // (A view of nothing is a texture view to `quick` too.)
                    self.textures_now(list);
                    self.write.set(n);
                    self.texture.set(n);
                }
            }
            Steady::Texture => {
                self.textures_now(list);
                self.texture.set(n);
            }
        }
    }

    fn refreshes_now(&mut self, list: &HostList) {
        let epoch = list.refresh_key().1;
        if epoch != self.refresh {
            self.refresh = epoch;
            self.read.clear();
            self.write.clear();
            self.buffers_emptied += 1;
        }
    }

    fn textures_now(&mut self, list: &HostList) {
        let writes = list.texture_writes();
        if writes != self.textures {
            self.textures = writes;
            self.texture.clear();
            self.textures_emptied += 1;
        }
    }

    /// Before a bind's first entry (and only then: an ask of a buffer
    /// object's copy at that bind saw every lock this count includes).
    fn objects_now(&mut self) {
        let opened = crate::bufobj::opened();
        if opened != self.opened {
            self.opened = opened;
            self.object_read.clear();
            self.objects_emptied += 1;
        }
    }
}

/// A staged entry of a list, for the report's counts (diagnostics builds):
/// its slot answered by the kept views' table, by the slot its record
/// carried, by the fallback (the binding thread's views of per-frame
/// memory, the views of placed memory kept by address), made now; the
/// list's first sight of the slot, a later one.
#[derive(Clone, Copy)]
enum Sight {
    Table,
    Carried,
    Fallback,
    Made,
    First,
    Repeat,
}

#[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
fn count_view(sight: Sight) {
    #[cfg(feature = "diagnostics")]
    crate::descriptor::host::drawstat::add(crate::descriptor::host::drawstat::SIGHTS + sight as usize, 1);
}

/// Bits by number, grown as set; emptied by the words set since.
#[derive(Default)]
struct Bits {
    words: Vec<u64>,
    set: Vec<u32>,
}

impl Bits {
    fn test(&self, n: usize) -> bool {
        self.words.get(n / 64).is_some_and(|w| w & 1 << (n % 64) != 0)
    }

    fn set(&mut self, n: usize) {
        let at = n / 64;
        if at >= self.words.len() {
            self.words.resize(at + 1, 0);
        }
        if self.words[at] == 0 {
            self.set.push(at as u32);
        }
        self.words[at] |= 1 << (n % 64);
    }

    fn clear(&mut self) {
        for at in self.set.drain(..) {
            self.words[at as usize] = 0;
        }
    }
}

/// Single dynamic slots a list takes at a time (`State::single`).
const SINGLES_AT_ONCE: u32 = 16;
// Even: where singles go in pairs (`State::single`), a batch holds whole pairs, so the
// slot behind a single is the batch's own.
const _: () = assert!(SINGLES_AT_ONCE % 2 == 0);

/// The most entries a table's list has: a selected entry past it (an index
/// from a root constant) is not written.
const LIST_MOST: u32 = 1 << 14;

/// How many of the entries of `table`, a handle that lies in `heap`
/// ([`crate::descriptor::Heap::index`]), lie in the heap: the first so
/// many. Entry k, at `table` + 32·k, is at or past the heap's start as
/// `table` is, so it lies in the heap exactly when it is below the heap's
/// end ([`crate::descriptor::Heap::end`]): when k < ceil((end − table) / 32).
/// Found once for a table, so that no entry's test divides; past these, an
/// entry has no record (`State::list_entry` names the null slot).
/// Whether `view` is of the kind a replacement's table view declares: an unordered access
/// view (with `uav`) or a shader resource view of a resource or of memory, a constant view read
/// as bytes beside the latter (`State::promoted`).
fn promoted_kind(view: &View, uav: bool) -> bool {
    match view {
        View::Unordered(..) | View::Placed(true, ..) => uav,
        View::Shader(..) | View::Placed(false, ..) => !uav,
        _ => false,
    }
}

fn entries_in(heap: &crate::descriptor::Heap, table: u64) -> u32 {
    u32::try_from(heap.end().saturating_sub(table).div_ceil(32)).unwrap_or(u32::MAX)
}

/// A table's constant view of `size` bytes at `address` inside a piece
/// (`crate::pieces`), not on 256 bytes of its buffer: where no program was
/// declared to write the piece, its bytes are its system copy's, read into
/// the list's scratch memory now, and the view reads them there. A piece's
/// system copy is final while the piece lives (a placed buffer's from its
/// place to its release; a vertex copy is not filled again after a bind).
/// None where a program was declared to write it (the card's bytes are not
/// the system copy's) or with no scratch memory: the copy on the card is
/// kept.
fn piece_constants(list: &HostList, address: u64, size: u32) -> Option<Constants> {
    let Some(from) = crate::pieces::readable_unwritten(address, u64::from(size), crate::pieces::Reader::Constants) else {
        crate::counts::card_constants(10);
        return None;
    };
    let Some((buffer, offset, _, to)) = list.scratch_view(u64::from(size)) else {
        crate::counts::card_constants(11);
        return None;
    };
    // SAFETY: `size` bytes of the list's scratch memory, which it holds
    // until its reset.
    let into = unsafe { std::slice::from_raw_parts_mut(to, size as usize) };
    if !crate::host::read_title(from as *const u8, into) {
        return None;
    }
    if constend::on() {
        // SAFETY: the room is the scratch memory's, in blocks of 256 bytes.
        unsafe { constend::zero_tail(to, size, None) };
    }
    Some(Constants::At(buffer.to_owned(), offset))
}

/// Where a draw reads the constants of a table's constant view
/// ([`table_constants`]).
enum Constants {
    /// In the heap view (`HostHeap::heap_view`), at this offset in units of
    /// 16 bytes: the card reads the fed heap's bytes where they are.
    InHeap(u32),
    /// At this byte of a buffer of the host's, on 256 bytes with room for
    /// the view: a raw view is made of them at a slot of the list's own.
    At(ID3D12Resource, u64),
}

/// Where a table's constant view of `size` bytes at `address` reads its
/// constants for a draw of `list`: in the heap view of `host`, the title's
/// graphics heap fed in the card's memory; the copy on the card where
/// flights write them; the host copy of memory the GPU owns (inside a
/// piece, off 256 bytes: the list's scratch memory, filled now from the
/// piece's system copy); else the list's scratch memory, filled
/// when it is submitted (none without scratch memory).
fn table_constants(
    list: &HostList,
    host: &crate::descriptor::host::HostHeap,
    memo: &mut Memo,
    once: &mut constonce::ConstantsOnce,
    address: u64,
    size: u32,
) -> Option<Constants> {
    #[cfg(feature = "diagnostics")]
    use crate::descriptor::host::drawstat;
    // Fed in the card's memory (`crate::heapfeed`): read where it is, at its
    // offset in the heap view. Its bytes are complete before the list is
    // closed (announced before, and the list's submission goes behind their
    // copies). The ask for its refresh moves no bytes: the submission reads
    // it as the list's read of that memory.
    if crate::heapfeed::holds(address, u64::from(size))
        && let Some(shadow) = memo.find(address, u64::from(size), Asker::Constants)
        && shadow.fed()
    {
        // (Read through constant buffer views too, their window must show all
        // its 64 KiB: `HostHeap::window_whole`.)
        if let Some(units) = host
            .heap_view(address, size)
            .filter(|&units| !leonida_shader::emit::constants_cbv_views() || host.window_whole(units))
        {
            shadow.refresh(list, address, u64::from(size), Ask::sized(Who::TableCbv, u64::from(size)));
            crate::counts::add(crate::counts::Of::ConstantsInPlace);
            #[cfg(feature = "diagnostics")]
            drawstat::add(drawstat::CONSTANTS_OFF_256, u64::from(!address.is_multiple_of(256)));
            return Some(Constants::InHeap(units));
        }
        // No heap view: on 256 bytes with the view's room, bound in the card
        // buffer where it is, as a root view is; else filled from title
        // memory below.
        if shadow.room(address) >= u64::from(size).next_multiple_of(256)
            && let Some(offset) = shadow.offset_in(address).filter(|at| at.is_multiple_of(256))
        {
            shadow.refresh(list, address, u64::from(size), Ask::sized(Who::TableCbv, u64::from(size)));
            return Some(Constants::At(shadow.buffer.clone(), offset));
        }
        #[cfg(feature = "diagnostics")]
        drawstat::add(drawstat::CONSTANTS_NOT_VIEWED, 1);
    }
    // Memory whose bytes are in a buffer on the card (what flights' shaders
    // write, or memory the GPU owns): read there. On 256 bytes with the
    // view's room they are read where they are, as the console reads them
    // and as a root view is (`root_view`): the title's barriers order the
    // read behind the write. Elsewhere the bytes are copied on the card
    // into the list's constants buffer, a copy between two transitions
    // behind a wait for every earlier store; or, inside a piece no program
    // writes, read on the CPU from its system copy.
    let on_card = |shadow: &std::sync::Arc<crate::shadow::Shadow>, which: usize| {
        shadow.refresh(list, address, u64::from(size), Ask::sized(Who::TableCbv, u64::from(size)));
        let gpu = shadow.gpu(address);
        let reason = if !gpu.is_multiple_of(256) {
            if address.is_multiple_of(256) {
                crate::counts::card_constants(7);
            }
            // Inside a piece: its system copy's bytes, read on the CPU with
            // no copy on the card where no program writes the piece
            // ([`piece_constants`]).
            if shadow.pieces_buffer() {
                crate::counts::card_constants(8);
                if let Some(at) = piece_constants(list, address, size) {
                    crate::counts::card_constants(9);
                    return Some(at);
                }
            }
            crate::counts::card_constants(which + 1);
            "not on 256 bytes of the host buffer"
        } else if shadow.room(address) < u64::from(size).next_multiple_of(256) {
            crate::counts::card_constants(which + 2);
            "no room for the view in the host buffer"
        } else if let Some(offset) = shadow.offset_in(address).filter(|at| at.is_multiple_of(256)) {
            crate::counts::card_constants(which);
            return Some(Constants::At(shadow.buffer.clone(), offset));
        } else {
            "not on 256 bytes of the host buffer's own bytes"
        };
        // The first copies in each 64 KiB of title memory, named: what the
        // title keeps there says what would let the view be bound.
        static NAMED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
        let (start, len) = shadow.span();
        let mut named = NAMED.lock().unwrap_or_else(|e| e.into_inner());
        if named.len() < 32 && !named.contains(&(address >> 16)) {
            named.push(address >> 16);
            tracing::debug!(
                "constant view: copied on the card ({reason}): title {address:#x}, {size} bytes, {:#x} bytes into \
                 the copy of {start:#x}+{len:#x}",
                address - start,
            );
        }
        drop(named);
        list.card_constants_at(shadow, address, u64::from(size)).map(|(buffer, at)| Constants::At(buffer, at))
    };
    if crate::host::late()
        && crate::host::flights_write(address as usize, address as usize + size as usize)
        && let Some(shadow) = memo.find(address, u64::from(size), Asker::Constants)
        && !shadow.writes_stay()
        && crate::host::flights_write_only(shadow, address as usize, address as usize + size as usize)
        && let Some(at) = on_card(shadow, 0)
    {
        return Some(at);
    }
    if (crate::regions::owned(address as usize, size as usize) || crate::pieces::holds(address, u64::from(size)))
        && let Some(shadow) = memo.find(address, u64::from(size), Asker::Constants)
        && shadow.owned()
        && let Some(at) = on_card(shadow, 3)
    {
        return Some(at);
    }
    if crate::regions::touches_owned(address as usize, size as usize) {
        crate::regions::refused(crate::regions::Refused::Constants, address as usize, size as usize);
    }
    // The same bytes filled before with no title write since in the list's
    // order: the fill would copy the same bytes (`LEONIDA_TABLE_CONSTANTS_ONCE`).
    let once_on = constonce::on();
    if once_on && let Some((buffer, offset)) = once.find(list, address, size) {
        return Some(Constants::At(buffer, offset));
    }
    let (buffer, offset, _, to) = list.scratch_view(u64::from(size))?;
    if constend::on() {
        // SAFETY: the room is the scratch memory's, in blocks of 256 bytes;
        // the fill writes the first `size` alone.
        unsafe { constend::zero_tail(to, size, None) };
    }
    list.defer_fill(to, address as *const u8, size as usize, crate::host::StepFrom::FillTable);
    rawviews::constants_filled();
    #[cfg(feature = "diagnostics")]
    drawstat::add(drawstat::CONSTANTS_FILLED, 1);
    let buffer = buffer.to_owned();
    if once_on {
        once.note(list, address, size, &buffer, offset);
    }
    Some(Constants::At(buffer, offset))
}

/// Diagnostics: the hash of the program of `pipeline` translated as `t`.
#[cfg(feature = "diagnostics")]
fn program_of(pipeline: usize, t: &crate::pipeline::Translated) -> String {
    crate::pipeline::host_pipeline(pipeline as This)
        .and_then(|p| p.stages.iter().find(|s| std::ptr::eq(s.translated(), t)))
        .map_or_else(|| "?".to_owned(), |s| s.shader.hash.to_string())
}

/// Draws recorded on the host GPU since the last frame line.
pub(crate) static DRAWN: AtomicU64 = AtomicU64::new(0);

/// Draws run on the host so far.
pub(crate) fn drawn() -> u64 {
    DRAWN.load(Ordering::Relaxed)
}

/// The draws traced since the last present (diagnostics builds, with
/// debug logging for this module): logged when the frame comes out black.
#[cfg(feature = "diagnostics")]
static FRAME: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The draws traced since the last call.
#[cfg(feature = "diagnostics")]
pub(crate) fn take_frame() -> Vec<String> {
    std::mem::take(&mut *FRAME.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Draws, mesh dispatches and dispatches recorded but not run on the host
/// (no host pipeline) since the last call.
pub(crate) fn take_dropped() -> u64 {
    DROPPED.swap(0, Ordering::Relaxed)
}

/// Leonida: draws and dispatches dropped because their pipeline is listed in `warm-bad.txt`
/// (the game never makes one, `crate::pipeline::is_listed_out`), since the last per-frame line ([`take_listed`]): a
/// hole in the picture a list made, which the per-frame mean of the drops rounded to 0 for a rare dispatch, and an
/// indirect one never reached.
static LISTED: AtomicU64 = AtomicU64::new(0);

/// Counts in [`LISTED`] a draw or dispatch of `this` that did not run, if its pipeline is kept out by a list.
fn count_listed(this: This) {
    count_listed_in(&LISTED, crate::pipeline::is_listed_out(this));
}

/// Leonida: the host pipeline of the title pipeline `this` for a dispatch (direct or indirect), as
/// [`crate::pipeline::host_pipeline`]; when there is none, a drop [`count_listed`] counts if a list keeps it out.
/// How many draws `State::vote_render_extent` takes one in.
const EXTENT_EVERY: u32 = 32;

fn host_or_listed<'a>(this: This) -> Option<&'a HostPipeline> {
    let p = crate::pipeline::host_pipeline(this);
    if p.is_none() {
        count_listed(this);
    }
    p
}

/// [`count_listed`] on `counter`, for a pipeline `listed` or not.
fn count_listed_in(counter: &AtomicU64, listed: bool) {
    if listed {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// The drops [`LISTED`] counted since the last call.
pub(crate) fn take_listed() -> u64 {
    LISTED.swap(0, Ordering::Relaxed)
}

/// What the per-frame line adds after its drops without a host pipeline for the `n` drops of pipelines a list keeps
/// out since its last line: nothing when there are none.
pub(crate) fn listed_text(n: u64) -> String {
    if n == 0 { String::new() } else { format!(", {n} since the last line for a pipeline listed bad or suspect") }
}

/// Draws and dispatches dropped since the last [`take_dropped`].
pub(crate) fn dropped_now() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}
/// A root SRV's dynamic slot in a list, and the host copy it shows.
type RootSlot = (u32, Option<std::sync::Arc<crate::shadow::Shadow>>);

/// Buffer views of the heap whose slot showed another host buffer than
/// the copy the pass brought up to date for them, since the start
/// (diagnostics; for the memory line). It stays 0 while the pass and the
/// slots agree.
#[cfg(feature = "diagnostics")]
pub(crate) static HEAP_VIEWS_ELSEWHERE: AtomicU64 = AtomicU64::new(0);
/// Draws that recorded their vertex buffers or index buffer on the host
/// list, and draws that found both as recorded ([`State::input_buffers`]).
#[cfg(feature = "diagnostics")]
static INPUT_SETS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// The diagnostics report's line of [`INPUT_SETS`].
#[cfg(feature = "diagnostics")]
pub(crate) fn input_report(frames: f64) {
    let n = |k: usize| INPUT_SETS[k].swap(0, Ordering::Relaxed) as f64 / frames;
    tracing::debug!(
        "vertex and index buffers per frame: draws that recorded them on their host list {:.0}, draws that found them as \
         recorded {:.0}",
        n(0),
        n(1)
    );
}
/// Passes over the view heap's buffer views for shaders that pick them by
/// index ([`State::heap_buffers`]), and the microseconds they took.
pub(crate) static HEAP_BUFFER_PASSES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_BUFFER_MICROS: AtomicU64 = AtomicU64::new(0);
/// Buffer views the pass looked at, and the host copies it refreshed.
pub(crate) static HEAP_PASS_VIEWS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Of the views looked at, by what named them: the slot was written; a
/// release ended its view; the host copies of its memory changed; a pass
/// over every slot (a heap's first, or after more releases or changes than
/// their logs keep); in a diagnostics build, the sweep's share
/// (`SWEEP_PASSES`).
pub(crate) static HEAP_PASS_WHY: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// What the sweep's looks found that none of the events had named
/// ([`Picks::unheard`]): a view that had ended; a view whose memory has no
/// copy any more; a copy where there was none; another copy; another range
/// of the same copy. While these stay 0 the events name every slot whose
/// answer changes, and the sweep finds nothing.
#[cfg(feature = "diagnostics")]
pub(crate) static HEAP_SWEEP_FOUND: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Passes in which the sweep comes round to every buffer view of the heap
/// once.
#[cfg(feature = "diagnostics")]
const SWEEP_PASSES: usize = 16;

/// What the pass over the buffer views shaders pick by index
/// ([`State::heap_buffers`]) keeps of a title slot from pass to pass.
struct Picked<T = crate::shadow::Shadow> {
    /// The host copy the slot's view reads and the range `[from, to)` it
    /// reads there; none while its memory has no copy.
    copy: Option<(std::sync::Arc<T>, u64, u64)>,
    /// The title memory whose host copies decide `copy`
    /// (`descriptor::host::buffer_copy_watched`).
    watch: (u64, u64),
    /// The view table's entry the slot's record names, if it names one.
    entry: Option<u32>,
}

impl<T> Picked<T> {
    fn same(&self, other: &Self) -> bool {
        self.entry == other.entry
            && self.watch == other.watch
            && match (&self.copy, &other.copy) {
                (None, None) => true,
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(&a.0, &b.0) && a.1 == b.1 && a.2 == b.2,
                _ => false,
            }
    }
}

/// The pass's slots of one host heap, with what names the ones to look at
/// again: a release by the entry of the view it ends, a change of host
/// copies by the memory it is told for.
struct Picks<T = crate::shadow::Shadow> {
    passes: u64,
    /// The counts of copy changes (`descriptor::stage::seq`) and of ended
    /// views (`descriptor::ended_count`) the last pass began at.
    seq: u64,
    ended: u64,
    /// Where the sweep's next share begins.
    #[cfg(feature = "diagnostics")]
    cursor: u32,
    slots: crate::host::FastMap<u32, Picked<T>>,
    /// The slots whose record names each table entry.
    by_entry: pickedby::By<u32>,
    /// The slots of each watched range.
    by_watch: pickedby::By<(u64, u64)>,
    /// Per host copy that slots' views read (by the copy's address): what
    /// they read of it ([`Span`]). Kept as slots are taken and put: a pass
    /// refreshes each copy over the span its views cover, and working the
    /// spans out from every slot at every pass was most of the pass (some
    /// 80,000 slots for 6,400 copies, each hashed into a map made anew).
    spans: crate::host::FastMap<usize, Span<T>>,
    /// The slots whose view reads a copy.
    views: u32,
    /// Cached snapshot of `(shadow, min_from, max_to)` for every entry in
    /// `spans`. Adding/removing a copy or moving an outer endpoint clears
    /// the cache immediately. A pass already using the old slice owns its own reference.
    published: Option<std::sync::Arc<[(std::sync::Arc<T>, u64, u64)]>>,
    /// What the looks ahead of the pass left for it (`crate::viewahead`);
    /// empty with the switch off.
    early: Early<T>,
}

/// [`Picks::early`].
struct Early<T> {
    /// The title's view heap the slots are of (`crate::descriptor::Heap`),
    /// as the last pass had it; 0: no pass yet. Alive while the lock of
    /// [`HEAP_PICKS`] is held and the heap has its entry there: its drop
    /// takes the entry out first ([`forget_heap`]).
    heap: usize,
    /// Every slot a look ahead was made of, or was to be, since the last
    /// pass: the pass looks at them all again.
    since: Vec<u32>,
    /// The slots of `since` at the last pass, which the next one looks at
    /// as well: made at that pass, as they were before the looks ahead,
    /// they would have been named for it by their making
    /// (`HostHeap::note_buffer`).
    again: Vec<u32>,
    /// Looks ahead since the last pass.
    rounds: u32,
    /// The pass's asks of its list, made ahead from `spans`.
    asks: Option<crate::host::HeapAsks>,
    /// While asks stand: the copies, by address, whose span came, went or
    /// moved since they were made. (The asks hold every copy they were made
    /// of: no address here is of two copies.)
    moved: crate::host::FastSet<usize>,
    stand: bool,
    /// With the switch on, from the heap's first pass: the ranges of
    /// [`Picks::by_watch`] in order.
    watched: Option<crate::viewahead::Watched>,
    /// Check mode: the pass as it was, made beside this one.
    beside: Option<Box<Beside<T>>>,
}

impl<T> Default for Early<T> {
    fn default() -> Self {
        Self {
            heap: 0,
            since: Vec::new(),
            again: Vec::new(),
            rounds: 0,
            asks: None,
            moved: Default::default(),
            stand: false,
            watched: None,
            beside: None,
        }
    }
}

/// The pass with no look ahead of it, beside the one with
/// (`LEONIDA_VIEW_PASS_AHEAD=check`): its own slots, and the slots written
/// that were taken from the heap's list since.
struct Beside<T> {
    picks: Picks<T>,
    written: Vec<u32>,
}

impl<T> Default for Picks<T> {
    fn default() -> Self {
        Self {
            passes: 0,
            seq: 0,
            ended: 0,
            #[cfg(feature = "diagnostics")]
            cursor: 0,
            slots: Default::default(),
            by_entry: Default::default(),
            by_watch: Default::default(),
            spans: Default::default(),
            views: 0,
            published: None,
            early: Early::default(),
        }
    }
}

/// The views of [`Picks`]' slots that read one host copy: where they begin
/// and end in title memory, each with the number of views there. The span
/// they cover is from the lowest beginning to the highest end.
struct Span<T = crate::shadow::Shadow> {
    shadow: std::sync::Arc<T>,
    from: std::collections::BTreeMap<u64, u32>,
    to: std::collections::BTreeMap<u64, u32>,
    min_from: u64,
    max_to: u64,
}

/// Monotonic per-frame gate for [`State::heap_buffers`]: `0` means no pass has
/// run yet and `frame + 1` stamps `frame`, so out-of-order recorder arrivals
/// (`11, 10, 11`) cannot regress the gate and re-admit a frame.
/// `saturating_add(1)` gives both `u64::MAX - 1` and `u64::MAX` the stamp
/// `u64::MAX`, which is admitted once.
pub(crate) fn admit_heap_pass_frame(last_stamp: &AtomicU64, frame: u64) -> bool {
    let stamp = frame.saturating_add(1);
    last_stamp.fetch_max(stamp, Ordering::AcqRel) < stamp
}

/// Per host view heap: what each slot's buffer view reads, kept from pass to
/// pass ([`Picks`]). A heap's entry is dropped with the heap
/// ([`forget_heap`]). Without that, entries for destroyed heaps outlive them
/// for the run, and a recycled `HostHeap` address would reuse stale passes,
/// slots, spans and copies — the stale state is the worse half of the bug.
static HEAP_PICKS: std::sync::Mutex<Option<std::collections::HashMap<usize, Picks>>> =
    std::sync::Mutex::new(None);

/// The host heap the last pass was of, as [`HEAP_PICKS`] has it: the one
/// looked at ahead of the next. 0: none yet.
static HEAP_AHEAD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// [`HEAP_PICKS`] for a thread of the title's: a look ahead that holds it
/// stops at its next slot.
fn picks_wanted() -> std::sync::MutexGuard<'static, Option<std::collections::HashMap<usize, Picks>>> {
    let _wanted = crate::viewahead::Wanted::new();
    HEAP_PICKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// One look at title slot `index` of `heap`, as the pass's own thread makes
/// it: its view made if it is not, its host copy found or made.
fn look_at(heap: &crate::descriptor::Heap, host: &crate::descriptor::host::HostHeap, index: u32) -> Option<Picked> {
    let handle = heap.handle(index)?;
    look_whole(host.mirror(index, handle, true)?, handle).1
}

/// `view`, which a slot whose record is at `handle` was just made from, with
/// what it reads.
fn look_whole(view: crate::descriptor::View, handle: u64) -> (crate::descriptor::View, Option<Picked>) {
    let picked = crate::descriptor::host::buffer_copy_watched(&view).map(|(found, watch)| {
        let copy = found.map(|((shadow, address, len), _)| (shadow.shared(), address, address + len));
        Picked { copy, watch, entry: crate::descriptor::entry_at(handle) }
    });
    (view, picked)
}

/// What a thread of the pass found of a slot (`crate::viewpass`).
enum Looked {
    /// No view there.
    Nothing,
    /// The look wrote nothing: the view the slot was made from, the asks of
    /// its copy, whose rest is the pass's own thread's, and the entry its
    /// record names.
    Read(crate::descriptor::View, Option<crate::descriptor::host::CopyAsked>, Option<u32>),
    /// The slot made and its copy asked for: its view and what it reads.
    Whole(crate::descriptor::View, Option<Picked>),
}

/// A look ahead of the next pass, on the thread of `crate::viewahead`: what
/// the pass would look at now is looked at, and the pass's asks are made,
/// until `stop` says a thread of the title's wants the heap. How many slots
/// were looked at; `None` where there is nothing to look ahead for (no pass
/// yet, none for a while, or a history that was lost: the pass then looks
/// at every slot itself).
pub(crate) fn look_ahead(stop: &dyn Fn() -> bool) -> Option<usize> {
    let mut kept = HEAP_PICKS.lock().unwrap_or_else(|e| e.into_inner());
    let picks = kept.as_mut()?.get_mut(&HEAP_AHEAD.load(Ordering::Relaxed))?;
    if picks.passes == 0 || picks.early.heap == 0 || stop() {
        return None;
    }
    if picks.early.rounds >= crate::viewahead::MOST_ROUNDS {
        // The title picks no buffers by index now: the asks let their
        // copies go.
        picks.early.asks = None;
        picks.asks_taken();
        return None;
    }
    if crate::descriptor::host::device_removed().is_some() {
        return None;
    }
    // SAFETY: the heap has its entry and the lock is held ([`Early::heap`]).
    let heap = unsafe { &*(picks.early.heap as *const crate::descriptor::Heap) };
    let host = heap.host()?;
    // The counts first, as the pass reads them.
    let seq = crate::descriptor::stage::seq();
    let ended = crate::descriptor::ended_count();
    let changes = crate::descriptor::stage::memory_changes_in(picks.seq, seq)?;
    let entries = crate::descriptor::ended_in(picks.ended, ended)?;
    if crate::viewahead::checks() && picks.early.beside.is_none() {
        picks.early.beside = Some(Box::new(Beside { picks: Picks::default(), written: Vec::new() }));
    }
    let slots = picks.begin_ahead(host.buffer_changes(), (seq, changes), (ended, entries));
    for (looked, &index) in slots.iter().enumerate() {
        if stop() {
            return Some(looked);
        }
        let now = look_at(heap, host, index);
        picks.update_with(index, now, true);
    }
    // The asks: made again where too much moved since the last ones.
    if picks.early.asks.is_none() || picks.early.moved.len() > 1024 {
        let spans = picks.spans.values().map(|span| (&span.shadow, span.min_from, span.max_to));
        if let Some(asks) = crate::host::HeapAsks::of(spans, stop) {
            picks.early.asks = Some(asks);
            picks.asks_stand();
        }
    }
    Some(slots.len())
}

/// Check mode: the pass as it is with no look ahead, beside the one just
/// made (`picks`, which looked at `slots`): its own events and its own
/// slots, looked at now. What it has that the pass has not is counted.
fn look_beside(heap: &crate::descriptor::Heap, host: &crate::descriptor::host::HostHeap, picks: &mut Picks, slots: &[u32]) {
    let Some(mut beside) = picks.early.beside.take() else { return };
    let old = &mut beside.picks;
    let mut named = std::mem::take(&mut beside.written);
    let changes = crate::descriptor::stage::changes_in(old.seq, picks.seq);
    let entries = crate::descriptor::ended_in(old.ended, picks.ended);
    let whole = match (old.passes, changes, entries) {
        (1.., Some(changes), Some(entries)) => {
            old.name(&mut named, entries, changes);
            false
        }
        _ => {
            named.extend(host.buffer_slots());
            named.extend(old.slots.keys().copied());
            true
        }
    };
    named.sort_unstable();
    named.dedup();
    (old.seq, old.ended) = (picks.seq, picks.ended);
    old.passes += 1;
    let mut found = crate::viewahead::Found { slots: named.len() as u64, ..Default::default() };
    for index in named {
        let now = look_at(heap, host, index);
        if !whole && slots.binary_search(&index).is_err() {
            found.unnamed += 1;
        }
        let has = picks.slots.get(&index);
        let same = match (has, &now) {
            (None, None) => true,
            (Some(has), Some(now)) => has.same(now),
            _ => false,
        };
        if !same {
            // Between the two looks the title went on: a slot an event
            // names since is the next pass's in both.
            let both = [has, now.as_ref()];
            let told = crate::descriptor::stage::changes_in(picks.seq, crate::descriptor::stage::seq()).map(joined);
            let gone = crate::descriptor::ended_in(picks.ended, crate::descriptor::ended_count());
            let since = host.buffer_changed(index)
                || told.is_none_or(|told| both.iter().flatten().any(|p| meets(&told, p.watch)))
                || gone.is_none_or(|gone| both.iter().flatten().filter_map(|p| p.entry).any(|entry| gone.contains(&entry)));
            *(if since { &mut found.unjudged } else { &mut found.stale }) += 1;
        }
        old.update_with(index, now, true);
    }
    crate::viewahead::found(found);
    picks.early.beside = Some(beside);
}

/// Check mode: what the list is to ask after the pass: each copy its views
/// read over the span they cover, and the copies it is only to hold.
fn expected_asks(picks: &Picks) -> crate::viewahead::Asks {
    let mut out = (Vec::new(), Vec::new());
    for (&key, span) in &picks.spans {
        if span.shadow.only_held() {
            out.1.push(key);
        } else {
            let (address, len) = span.shadow.refreshed_range(span.min_from, span.max_to - span.min_from);
            out.0.push((key, address, len));
        }
    }
    out
}

/// Drops the per-heap buffer-view cache when a title descriptor heap's
/// `HostHeap` is destroyed (`crate::descriptor::Heap::drop`).
pub(crate) fn forget_heap(host: &crate::descriptor::host::HostHeap) {
    forget_heap_at(std::ptr::from_ref(host) as usize);
}

/// [`forget_heap`] by the address `heap_buffers` keys `Picks` by.
fn forget_heap_at(host_ptr: usize) {
    // Take the entry out under the lock and drop it after: a large view
    // heap's `Picks` holds tens of thousands of entries and `Arc<Shadow>`s,
    // and every recording thread passes through this mutex.
    let gone = picks_wanted()
        .as_mut()
        .and_then(|kept| kept.remove(&host_ptr));
    drop(gone);
}

impl<T> Picks<T> {
    #[cfg(test)]
    fn take(&mut self, slot: u32) {
        self.update_with(slot, None, true);
    }

    #[cfg(test)]
    fn put(&mut self, slot: u32, picked: Picked<T>) {
        self.update_with(slot, Some(picked), true);
    }

    /// The slots a pass looks at besides those written (already in
    /// `slots`): those whose view one of `entries` was, and those whose
    /// watched memory one of `changes` meets. How many of each.
    fn name(&self, slots: &mut Vec<u32>, entries: Vec<u32>, changes: Vec<(u64, u64)>) -> [usize; 2] {
        let written = slots.len();
        for entry in entries {
            slots.extend(self.by_entry.get(&entry).into_iter().flat_map(pickedby::Slots::iter));
        }
        let released = slots.len();
        if !changes.is_empty() {
            let changes = joined(changes);
            match &self.early.watched {
                Some(watched) if watched.pays(changes.len()) => watched.meeting(&changes, |watch| {
                    slots.extend(self.by_watch.get(&watch).into_iter().flat_map(pickedby::Slots::iter));
                }),
                _ => {
                    for (watch, at) in &self.by_watch {
                        if meets(&changes, *watch) {
                            slots.extend(at.iter());
                        }
                    }
                }
            }
        }
        [released - written, slots.len() - released]
    }

    /// A look ahead of the pass begins: the slots to look at, of those
    /// `written` since the last look or pass, with `entries` ended and
    /// `changes` told up to the counts `ended` and `seq`. They are the
    /// pass's to look at again, whether the look ahead gets to them or not.
    fn begin_ahead(
        &mut self,
        written: Vec<u32>,
        (seq, changes): (u64, Vec<(u64, u64)>),
        (ended, entries): (u64, Vec<u32>),
    ) -> Vec<u32> {
        if let Some(beside) = &mut self.early.beside {
            beside.written.extend_from_slice(&written);
        }
        let mut slots = written;
        self.name(&mut slots, entries, changes);
        slots.sort_unstable();
        slots.dedup();
        self.seq = seq;
        self.ended = ended;
        self.early.rounds += 1;
        self.early.since.extend_from_slice(&slots);
        self.early.since.sort_unstable();
        self.early.since.dedup();
        slots
    }

    /// The pass takes over from the looks ahead of it: the slots they were
    /// made of since the last pass, and those of the pass before, go into
    /// `slots`.
    fn take_over(&mut self, slots: &mut Vec<u32>) {
        let early = &mut self.early;
        slots.extend_from_slice(&early.since);
        slots.append(&mut early.again);
        early.again = std::mem::take(&mut early.since);
        early.rounds = 0;
    }

    /// Asks were made of every span as it is now ([`Early::asks`]).
    fn asks_stand(&mut self) {
        self.early.stand = true;
        self.early.moved.clear();
    }

    /// The asks made ahead are taken, or let go: the copies to leave out
    /// of them, by address, and the spans to ask besides.
    #[allow(clippy::type_complexity)]
    fn asks_taken(&mut self) -> (crate::host::FastSet<usize>, Vec<(std::sync::Arc<T>, u64, u64)>) {
        self.early.stand = false;
        let moved = std::mem::take(&mut self.early.moved);
        let now = moved.iter().filter_map(|key| self.spans.get(key));
        let now = now.map(|span| (span.shadow.clone(), span.min_from, span.max_to)).collect();
        (moved, now)
    }

    /// Updates `slot` to `now`, skipping all index/span mutations when nothing
    /// changed. (The pass calls [`Self::update_with`] with its switch.)
    #[cfg(test)]
    fn update(&mut self, slot: u32, now: Option<Picked<T>>) {
        self.update_with(slot, now, true);
    }

    /// [`Self::update`] with the `LEONIDA_OPT_HEAP_SPANS` switch given: off,
    /// the slot is taken and put back even when nothing changed.
    fn update_with(&mut self, slot: u32, now: Option<Picked<T>>, skip_same: bool) {
        if let Some(change) = self.note(slot, now, skip_same) {
            self.tell_one(change);
        }
    }

    /// Returns the cached snapshot of `(shadow, min_from, max_to)` for every
    /// copy in `spans`, rebuilding only when a span was added, removed, or
    /// changed its outer endpoints. (The pass calls
    /// [`Self::published_spans_with`] with its switch.)
    #[cfg(test)]
    fn published_spans(&mut self) -> std::sync::Arc<[(std::sync::Arc<T>, u64, u64)]> {
        self.published_spans_with(true)
    }

    /// [`Self::published_spans`] with the `LEONIDA_OPT_HEAP_SPANS` switch
    /// given: off, the snapshot is built anew from `spans` at every pass.
    fn published_spans_with(&mut self, cached: bool) -> std::sync::Arc<[(std::sync::Arc<T>, u64, u64)]> {
        if !cached {
            self.published = None;
        }
        let snapshot = self.published.get_or_insert_with(|| {
            let built: Vec<_> =
                self.spans.values().map(|span| (span.shadow.clone(), span.min_from, span.max_to)).collect();
            std::sync::Arc::from(built)
        });
        snapshot.clone()
    }

    /// What a look at a slot no event named found changed, as an index of
    /// [`HEAP_SWEEP_FOUND`]: `before` and `now` what was kept of the slot
    /// and what is, `alive` whether its record names a view now.
    #[cfg(feature = "diagnostics")]
    fn unheard(before: Option<&Picked<T>>, alive: bool, now: Option<&Picked<T>>) -> Option<usize> {
        let had = before.and_then(|p| p.copy.as_ref());
        let has = now.and_then(|p| p.copy.as_ref());
        match (had, has) {
            (_, None) if before.is_some() && !alive => Some(0),
            (Some(_), None) => Some(1),
            (None, Some(_)) => Some(2),
            (Some(a), Some(b)) if !std::sync::Arc::ptr_eq(&a.0, &b.0) => Some(3),
            (Some(a), Some(b)) if (a.1, a.2) != (b.1, b.2) => Some(4),
            _ => None,
        }
    }
}

/// `ranges` in order, those that meet joined.
fn joined(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut write = 0;
    for read in 0..ranges.len() {
        let (start, end) = ranges[read];
        if write > 0 && start <= ranges[write - 1].1 {
            ranges[write - 1].1 = ranges[write - 1].1.max(end);
        } else {
            ranges[write] = (start, end);
            write += 1;
        }
    }
    ranges.truncate(write);
    ranges
}

#[cfg(test)]
mod root_constants_tests {
    use super::root_constants_at;

    /// The view lies on 256 bytes at or before the constants, its first row theirs; constants
    /// whose reads could pass the last 64 KiB piece their buffer has memory in are refused.
    #[test]
    fn a_root_view_begins_at_its_constants_and_stays_in_mapped_memory() {
        let base = 0x1_2345_0000u64;
        for at in [0u64, 16, 240, 256, 0x1230] {
            let (gpu, row) = root_constants_at(base + at, 0x10000 - at, 64).unwrap();
            assert!(gpu.is_multiple_of(256) && row < 16);
            assert_eq!(gpu + u64::from(row) * 16, base + at);
        }
        // The buffer ends 32 bytes on, in the middle of a piece: the rest of the piece is memory.
        assert!(root_constants_at(base + 0x100, 32, 0x400).is_some());
        // It ends with its piece.
        assert!(root_constants_at(base + 0xFF00, 0x100, 0x100).is_some());
        assert!(root_constants_at(base + 0xFF00, 0x100, 0x104).is_none());
        assert!(root_constants_at(base, 0, 16).is_none());
    }
}

#[cfg(test)]
mod promoted_constants_tests {
    use super::{MOST_CONSTANTS, State, promoted_bytes};

    #[test]
    fn a_replacement_is_given_the_views_bytes_or_up_to_its_last_fixed_read() {
        assert_eq!(promoted_bytes(80, None), 80);
        assert_eq!(promoted_bytes(80, Some(64)), 80);
        assert_eq!(promoted_bytes(80, Some(84)), 84);
        assert_eq!(promoted_bytes(1 << 20, None), MOST_CONSTANTS);
        assert_eq!(promoted_bytes(16, Some(u32::MAX)), MOST_CONSTANTS);
    }

    /// The scratch memory taken says what is copied at the list's submission.
    #[test]
    #[ignore = "requires D3D12; constants in memory of the test's own, no title"]
    fn a_replacements_constants_are_copied_once_a_list_and_no_further_than_the_view() {
        let list = crate::host::host().unwrap().new_list().unwrap();
        let mut state = Box::<State>::default();
        // On 16 bytes and not on 256, as the title's transient constants are.
        let memory = vec![0x5au8; 1 << 17];
        let at = (memory.as_ptr() as u64).next_multiple_of(256) + 16;
        let used = || list.scratch(1).unwrap().0;
        let before = used();
        let first = state.promoted_constants(&list, at, 80, Some(64)).unwrap();
        assert!(first.is_multiple_of(256));
        assert_eq!(used() - before, 512, "one block of 256 bytes, not 64 KiB");
        assert_eq!(state.promoted_constants(&list, at, 80, Some(64)), Some(first), "the same bytes: the same copy");
        assert_ne!(state.promoted_constants(&list, at + 96, 80, None), Some(first));
        list.close();
        list.release();
    }
}

#[cfg(test)]
mod joined_in_place_tests {
    use super::joined;

    #[test]
    fn joins_overlapping_adjacent_and_nested_ranges_in_place() {
        let mut ranges = Vec::with_capacity(16);
        ranges.extend([
            (20, 30),
            (10, 20),
            (12, 15),
            (35, 40),
            (35, 38),
            (50, 60),
        ]);
        let capacity = ranges.capacity();

        let joined = joined(ranges);

        assert_eq!(joined, [(10, 30), (35, 40), (50, 60)]);
        assert_eq!(joined.capacity(), capacity);
    }

    #[test]
    fn joins_empty_ranges_without_allocating() {
        let ranges = Vec::new();
        let joined = joined(ranges);
        assert!(joined.is_empty());
    }
}

/// Whether one of the ranges of [`joined`] meets `[start, end)`.
fn meets(joined: &[(u64, u64)], (start, end): (u64, u64)) -> bool {
    // The first that ends past `start`: they are apart, so in order by
    // their ends too.
    let k = joined.partition_point(|r| r.1 <= start);
    joined.get(k).is_some_and(|r| r.0 < end)
}
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Marks the last traced draw as not run on the host.
#[cfg(feature = "diagnostics")]
fn dropped(pipeline: usize) {
    crate::pipeline::note_drop(pipeline as This);
    if let Some(last) = FRAME.lock().unwrap_or_else(|e| e.into_inner()).last_mut() {
        last.push_str(" DROPPED");
    }
}

/// Dispatches run on the host so far.
pub(crate) static DISPATCHED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn dispatched() -> u64 {
    DISPATCHED.load(Ordering::Relaxed)
}

/// The host address of a root constant buffer view: its buffer's host
/// copy, or for a constant buffer not 256-byte aligned there (the console
/// needs 16) a copy in upload memory.
/// shortcut: a root view has no size; constant buffers are taken as 64 KiB
/// (cut at their buffer's end).
///
/// `size`: what the engine's setter stored for the view (0: nothing).
fn root_view(list: &HostList, memo: &mut Memo, address: u64, size: u64) -> Option<u64> {
    match root_constants(list, memo, address, size, MOST_CONSTANTS)? {
        RootConstants::At(gpu) => Some(gpu),
        RootConstants::ToCopy(len) => {
            let (gpu, to) = list.scratch(len)?;
            list.defer_fill(to, address as *const u8, len as usize, crate::host::StepFrom::FillRoot);
            Some(gpu)
        }
    }
}

/// What a constant buffer view reads at most.
const MOST_CONSTANTS: u64 = 1 << 16;

/// Where the card finds the bytes of a root constant view ([`root_constants`]).
enum RootConstants {
    /// At this host address, on 256 bytes.
    At(u64),
    /// Nowhere on 256 bytes: this many of them are to be copied for the list.
    ToCopy(u64),
}

/// The bytes a root constant view at `address` reads, `most` of them at most
/// (and no more than their buffer has left), brought up to date for `list`
/// where the card holds them. None without a host copy.
fn root_constants(list: &HostList, memo: &mut Memo, address: u64, size: u64, most: u64) -> Option<RootConstants> {
    // A root view at a null address: a buffer of zeros, what a null view
    // reads, and no copy of the memory from 0 on.
    if crate::shadow::in_null_page(address) {
        return crate::shadow::zeros().map(RootConstants::At);
    }
    let shadow = memo.find(address, 1, Asker::RootCbv)?;
    let left = shadow.left(address);
    #[cfg(feature = "diagnostics")]
    crate::copystat::ROOT_WINDOW_REACH.note(shadow.window(), size, left);
    let len = left.min(most);
    let gpu = shadow.gpu(address);
    // Who asks: with the engine's size, it is what the reader may read.
    let ask = if size != 0 { Ask::sized(Who::RootCbv, size) } else { Ask::sizeless(Who::RootCbv) };
    if gpu % 256 == 0 {
        shadow.refresh(list, address, len, ask);
        return Some(RootConstants::At(gpu));
    }
    // Memory the GPU owns: from its host copy, on the card where the list
    // stands.
    if shadow.owned() {
        shadow.refresh(list, address, len, ask);
        if let Some(gpu) = list.card_constants(shadow, address, len) {
            crate::counts::card_constants(6);
            return Some(RootConstants::At(gpu));
        }
        crate::regions::refused(crate::regions::Refused::Constants, address as usize, len as usize);
    }
    Some(RootConstants::ToCopy(len))
}

/// The bytes a replacement reads at most of a constant view of `size` bytes
/// bound as a root view ([`State::promoted_constants`]): the view's, which is
/// all the translation reads through the table ([`table_constants`]), or up
/// to the `end` of the stage's fixed reads where they pass it.
fn promoted_bytes(size: u32, end: Option<u32>) -> u64 {
    u64::from(size.max(end.unwrap_or(0))).min(MOST_CONSTANTS)
}

/// The user-data dword `USER_VIEW_BIAS` of the root view at `slot` of
/// `roots`: what `find` gives for its address, the bytes it begins past 16 in
/// its host copy ([`bias_in`]; `State::root_uav`, `State::root_srv`), or in a block
/// of `blocks` the list handed out (on 16 bytes in title memory and in the
/// list's upload memory alike).
/// shortcut: found again here, not taken from the list's slot.
fn view_bias(
    roots: &[Root],
    blocks: &[UploadBlock],
    slot: u8,
    find: impl FnOnce(u64) -> Option<u32>,
) -> u32 {
    let Some(&Root::View(address, _)) = roots.get(usize::from(slot)) else {
        return 0;
    };
    if blocks.iter().any(|b| b.start <= address && address - b.start < b.len) {
        return (address & 15) as u32;
    }
    find(address).unwrap_or(0)
}

/// The bytes `address` lies past 16 in the host buffer of its copy `s`.
fn bias_in(s: &crate::shadow::Shadow, address: u64) -> u32 {
    // SAFETY: a live buffer.
    let base = unsafe { s.buffer.GetGPUVirtualAddress() };
    ((s.gpu(address) - base) & 15) as u32
}

/// Brings a root shader resource view at `address` in `shadow` up to date
/// for a draw: with a `size` from the engine's setter (`crate::rootsize`)
/// that many bytes, copied whole at submission with nothing asked of the
/// guards (`Shadow::refresh_exact`); without one `len` bytes from there,
/// as root views always were. Counted either way (diagnostics).
fn refresh_root_srv(list: &HostList, shadow: &std::sync::Arc<crate::shadow::Shadow>, address: u64, size: u64, len: u64) {
    let left = shadow.left(address);
    if size != 0 {
        let len = size.min(left);
        #[cfg(feature = "diagnostics")]
        {
            crate::rootsize::used(false, address, size, len, left);
            crate::finals::view_bound(address as usize, len as usize);
        }
        shadow.refresh_exact(list, address, len, Ask::sized(Who::RootSrvSized, size));
        return;
    }
    #[cfg(feature = "diagnostics")]
    crate::rootsize::used(false, address, size, len, left);
    shadow.refresh(list, address, len, Ask::sizeless(Who::RootSrv));
}

/// Binds host address `gpu` as the root view of `kind` (`Arg::Srv` or
/// `Arg::Cbv`) at `param`, or with none the buffer of zeros
/// (`crate::shadow::zeros`, 64 KiB: what a null view reads, and as much as
/// a constant buffer view reads). False if there is nothing to bind.
fn root_at(sent: &mut Sent, list: &HostList, kind: Arg, gpu: Option<u64>, param: u32, compute: bool) -> bool {
    let Some(gpu) = crate::viewguard::root_source(gpu, crate::shadow::zeros) else {
        return false;
    };
    // SAFETY: an open list; the address is in a buffer the list holds, or
    // in the buffer of zeros, which lives as long as the process.
    unsafe { sent.set(list, compute, param, kind, gpu) };
    true
}

/// A kind of root argument a bind sends a host list ([`Sent`]).
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Arg {
    Srv = 1,
    Cbv,
    Uav,
    Table,
    Constants,
}

/// One root parameter's argument as the host list has it.
#[derive(Default)]
struct Had {
    /// 0 while not known, else the [`Arg`].
    kind: u8,
    /// A view's address or a table's handle.
    value: u64,
    /// A block of constants.
    words: Vec<u32>,
}

/// The root arguments the host list has, by bind point (graphics, compute)
/// and root parameter, as the binds sent them under the root signature set
/// there ([`State::host_roots`]): a bind sends an argument only if it is
/// another than the list has. A list keeps its root arguments from draw to
/// draw while the root signature stays, and vkd3d-proton does not compare
/// them: every set marks its parameter dirty, and the next draw sends the
/// driver what is dirty (the constants, the tables' offsets, the root
/// descriptors), equal or not.
///
/// Known from the root signature's set on ([`Sent::begin`]). Whatever else
/// sets root arguments on the list, a pass of the layer's, sets its own
/// root signature for them, after which the next bind sets the pipeline's
/// again (`State::host_compute_lost`, `State::set_again`). A dword written
/// alone into a block of constants leaves the block not known
/// ([`Sent::forget`]).
#[derive(Default)]
struct Sent {
    had: [Vec<Had>; 2],
}

impl Sent {
    /// A root signature was set at the bind point: none of its arguments is
    /// known.
    fn begin(&mut self, compute: bool) {
        self.had[usize::from(compute)].iter_mut().for_each(|h| h.kind = 0);
    }

    fn forget(&mut self, compute: bool, param: u32) {
        if let Some(h) = self.had[usize::from(compute)].get_mut(param as usize) {
            h.kind = 0;
        }
    }

    fn at(&mut self, compute: bool, param: u32) -> &mut Had {
        let had = &mut self.had[usize::from(compute)];
        if had.len() <= param as usize {
            had.resize_with(param as usize + 1, Had::default);
        }
        &mut had[param as usize]
    }

    /// Sets the view at address `value`, or the table at handle `value`, at
    /// root parameter `param`, unless the list has it there.
    ///
    /// # Safety
    /// An open list with the root signature of `param` set; the address is
    /// in memory that lives until the list has run, the handle in the bound
    /// heap.
    unsafe fn set(&mut self, list: &HostList, compute: bool, param: u32, kind: Arg, value: u64) {
        use crate::tablefill::{N, add};
        let table = kind == Arg::Table;
        let had = self.at(compute, param);
        if (had.kind, had.value) == (kind as u8, value) {
            add(if table { N::RootTablesSame } else { N::RootViewsSame }, 1);
            return;
        }
        (had.kind, had.value) = (kind as u8, value);
        add(if table { N::RootTables } else { N::RootViews }, 1);
        let l = &list.list;
        // SAFETY: the caller's.
        unsafe {
            match (kind, compute) {
                (Arg::Srv, false) => l.SetGraphicsRootShaderResourceView(param, value),
                (Arg::Srv, true) => l.SetComputeRootShaderResourceView(param, value),
                (Arg::Cbv, false) => l.SetGraphicsRootConstantBufferView(param, value),
                (Arg::Cbv, true) => l.SetComputeRootConstantBufferView(param, value),
                (Arg::Uav, false) => l.SetGraphicsRootUnorderedAccessView(param, value),
                (Arg::Uav, true) => l.SetComputeRootUnorderedAccessView(param, value),
                (Arg::Table, false) => l.SetGraphicsRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: value }),
                (Arg::Table, true) => l.SetComputeRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: value }),
                (Arg::Constants, _) => unreachable!("constants use Sent::constants"),
            }
        }
    }

    /// Update the same per-list state used by begin and forget, returning
    /// the word range the caller must write at this bind point.
    fn update_constants(&mut self, compute: bool, param: u32, values: &[u32]) -> std::ops::Range<usize> {
        let had = self.at(compute, param);
        let previous = (had.kind == Arg::Constants as u8).then_some(had.words.as_slice());
        let range = constant_span(previous, values);
        if range.is_empty() {
            return range;
        }
        had.kind = Arg::Constants as u8;
        let changed = &values[range.clone()];
        if had.words.len() == values.len() {
            had.words[range.clone()].copy_from_slice(changed);
        } else {
            had.words.clear();
            had.words.extend_from_slice(values);
        }
        range
    }

    /// Sets the constants `values`, the whole of root parameter `param`,
    /// unless the list has them there.
    ///
    /// # Safety
    /// An open list with the root signature of `param` set; `values` covers
    /// the parameter.
    unsafe fn constants(&mut self, list: &HostList, compute: bool, param: u32, values: &[u32]) {
        use crate::tablefill::{N, add};
        let range = self.update_constants(compute, param, values);
        if range.is_empty() {
            add(N::RootConstantsSame, 1);
            return;
        }
        let changed = &values[range.clone()];
        add(N::RootConstants, 1);
        let (l, count, offset) = (&list.list, changed.len() as u32, range.start as u32);
        // SAFETY: the caller covers the parameter. Words outside the span are
        // already set on this list for this signature and bind point.
        unsafe {
            if compute {
                l.SetComputeRoot32BitConstants(param, count, changed.as_ptr().cast(), offset);
            } else {
                l.SetGraphicsRoot32BitConstants(param, count, changed.as_ptr().cast(), offset);
            }
        }
    }
}

// D3D12 preserves untouched root constants. Keep one call even when
// unchanged words separate the first and last changed word.
fn constant_span(old: Option<&[u32]>, new: &[u32]) -> std::ops::Range<usize> {
    let Some(old) = old.filter(|v| v.len() == new.len()) else {
        return 0..new.len();
    };
    if old == new {
        return 0..0;
    }
    let first = old.iter().zip(new).position(|(a, b)| a != b).unwrap();
    let tail = old[first + 1..]
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    first..new.len() - tail
}
#[cfg(test)]
mod names_the_same_tests {
    use super::{OWED, names_the_same, sized_for};
    use crate::tablefill::{CBV, CLASS_SHIFT, SRV, UAV};

    fn entry(k: u32, class: u32) -> u32 {
        k | class << CLASS_SHIFT
    }

    #[test]
    fn the_same_entries_with_a_record_each_carry() {
        let now = [entry(0, SRV), entry(1, SRV), entry(4, UAV), entry(7, CBV)];
        // (The list before keeps its entries' other bits: they are not the shape.)
        let before =
            [entry(0, SRV) | OWED, entry(1, SRV), entry(4, UAV) | 1 << 30, entry(7, CBV)];
        assert!(names_the_same(&now, &before, 4));
        assert!(names_the_same(&[], &[], 0));
    }

    #[test]
    fn another_index_class_or_length_does_not_carry() {
        let now = [entry(0, SRV), entry(1, SRV)];
        assert!(!names_the_same(&now, &[entry(0, SRV), entry(2, SRV)], 2));
        assert!(!names_the_same(&now, &[entry(0, SRV), entry(1, UAV)], 2));
        assert!(!names_the_same(&now, &[entry(0, SRV)], 2));
    }

    /// Issue 3844: seven entries and seven before them, with six records,
    /// was built from the list before and wrote a seventh record.
    #[test]
    fn a_list_before_short_of_records_does_not_carry() {
        let now: Vec<u32> = (0..7).map(|k| entry(k, SRV)).collect();
        assert!(!names_the_same(&now, &now, 6));
        assert!(!names_the_same(&now, &now, 8));
        assert!(names_the_same(&now, &now, 7));
    }

    /// The words and the places are read and written by an entry's index
    /// in the same build: a list before whose sizes are not a whole build's
    /// for the table does not carry either.
    #[test]
    fn words_or_places_of_another_size_do_not_carry() {
        assert!(sized_for(7, 7, 7));
        assert!(sized_for(0, 1, 1));
        assert!(!sized_for(7, 6, 6));
        assert!(!sized_for(7, 8, 8));
        assert!(!sized_for(7, 7, 6));
        assert!(!sized_for(0, 0, 0));
    }
}

#[cfg(test)]
mod constant_span_tests {
    use super::{State, constant_span};

    #[test]
    fn root_changes_and_list_reset_invalidate_cached_words() {
        let mut state = State::default();
        let a = [1, 2, 3, 4];
        let b = [1, 9, 3, 4];
        // Stand in only for the D3D12 call. Use the real signature cache,
        // invalidation operations and range selection on both bind points.
        state.bind_root_if_changed(false, 1, || {});
        state.bind_root_if_changed(true, 1, || {});
        assert_eq!(state.sent.update_constants(false, 0, &a), 0..4);
        assert_eq!(state.sent.update_constants(false, 1, &a), 0..4);
        assert_eq!(state.sent.update_constants(true, 0, &a), 0..4);
        state.bind_root_if_changed(false, 1, || panic!("same signature rebound"));
        assert_eq!(state.sent.update_constants(false, 0, &b), 1..2);
        assert_eq!(state.sent.update_constants(false, 0, &b), 0..0);

        // An isolated word write invalidates just its parameter.
        state.sent.forget(false, 0);
        assert_eq!(state.sent.update_constants(false, 0, &b), 0..4);
        assert_eq!(state.sent.update_constants(false, 1, &a), 0..0);

        // A graphics signature change leaves the compute arguments intact.
        state.bind_root_if_changed(false, 2, || {});
        assert_eq!(state.sent.update_constants(false, 0, &a), 0..4);
        assert_eq!(state.sent.update_constants(false, 1, &a), 0..4);
        assert_eq!(state.sent.update_constants(true, 0, &b), 1..2);
        state.host_compute_lost();
        state.bind_root_if_changed(true, 1, || {});
        assert_eq!(state.sent.update_constants(true, 0, &b), 0..4);
        assert_eq!(state.sent.update_constants(false, 0, &a), 0..0);

        // Reset and reuse the same list, signatures and values.
        state.reset(std::ptr::null());
        state.bind_root_if_changed(false, 2, || {});
        state.bind_root_if_changed(true, 1, || {});
        assert_eq!(state.sent.update_constants(false, 0, &a), 0..4);
        assert_eq!(state.sent.update_constants(true, 0, &b), 0..4);
    }

    #[test]
    fn root_invalidation_and_constant_span() {
        let a = [1, 2, 3, 4, 5, 6];
        let b = [1, 7, 3, 8, 5, 6];
        assert_eq!(constant_span(None, &a), 0..6);
        assert_eq!(constant_span(Some(&a[..3]), &a), 0..6);
        assert_eq!(constant_span(Some(&a), &a), 0..0);
        assert_eq!(constant_span(Some(&a), &b), 1..4);
    }
    #[test]
    fn changing_constants_reconstruct_every_word() {
        let mut seed = 23u64;
        for len in 1..=64 {
            let mut old = vec![0; len];
            for i in 0..500 {
                let mut new = old.clone();
                for _ in 0..i % 9 {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    new[(seed >> 32) as usize % len] = seed as u32;
                }
                let r = constant_span((i % 13 != 0).then_some(old.as_slice()), &new);
                if i % 13 == 0 {
                    assert_eq!(r, 0..len);
                }
                old[r.clone()].copy_from_slice(&new[r]);
                assert_eq!(old, new);
            }
        }
    }
}

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

/// The words between the starts of two lists read through root constant buffers (256 bytes).
const ROOT_LIST_WORDS: usize = 64;

/// The root view of constants at `gpu`, of which a program reads the first `end` bytes: its
/// address, on 256 bytes, and the row of 16 bytes the constants begin at there. `room`: the bytes
/// from `gpu` to the end of their buffer. None where a read could pass the 64 KiB piece of memory
/// the buffer ends in (a root view has no bounds).
fn root_constants_at(gpu: u64, room: u64, end: u32) -> Option<(u64, u32)> {
    let mapped = (gpu + room).next_multiple_of(1 << 16);
    if room == 0 || gpu + u64::from(end).next_multiple_of(16) > mapped {
        once!(room, end, "root constants: a program reads past the buffer its constants lie in, it reads zeros");
        return None;
    }
    Some((gpu & !255, ((gpu & 255) / 16) as u32))
}

/// 64 KiB of zeros, and a list of null slots (`null`) as long, for root constant buffers with
/// nothing to show: their addresses. Made once.
fn root_fills(null: u32) -> Option<(u64, u64)> {
    static MADE: std::sync::OnceLock<Option<(ID3D12Resource, u64, u32)>> = std::sync::OnceLock::new();
    const BYTES: usize = 1 << 16;
    let &(_, gpu, of) = MADE
        .get_or_init(|| {
            let (buffer, to) = crate::host::host()?.upload_buffer(crate::hostmem::Pool::Bind, 2 * BYTES as u64)?;
            crate::host::name(&buffer, || "root constant buffers: zeros, and a list of null slots".into());
            // SAFETY: a mapped buffer of `2 * BYTES` bytes nothing else uses yet.
            let gpu = unsafe {
                std::ptr::write_bytes(to, 0, BYTES);
                std::slice::from_raw_parts_mut(to.add(BYTES).cast::<u32>(), BYTES / 4).fill(null);
                buffer.GetGPUVirtualAddress()
            };
            Some((buffer, gpu, null))
        })
        .as_ref()?;
    if of != null {
        once!(of, null, "root constant buffers: two view heaps end their title slots at different null slots");
    }
    Some((gpu, gpu + BYTES as u64))
}

/// The scratch (or vertex-range) size `rects * factor * stride`, refusing
/// overflow instead of wrapping: a wrapped size would hand the GPU a tiny
/// buffer for a huge draw.
fn rects_scratch_len(rects: u64, factor: u64, stride: u64) -> Option<u64> {
    rects.checked_mul(factor)?.checked_mul(stride)
}

/// Whether a list can be built from the list before it ([`State::stand`]):
/// the layout, read now, names the same entries in the same order (each
/// its index and class), and the list before holds a record for each. The
/// last is the list's own invariant, and a list that breaks it is built
/// whole: a build from it would read and write records it does not have.
fn names_the_same(entries: &[u32], before: &[u32], records: usize) -> bool {
    const SHAPE: u32 = crate::tablefill::INDEX | 3 << crate::tablefill::CLASS_SHIFT;
    entries.len() == before.len()
        && records == entries.len()
        && entries.iter().zip(before).all(|(e, old)| (e ^ old) & SHAPE == 0)
}

/// Whether the words of the list before, and the places of their entries,
/// are sized as a whole build sizes them for a table of `count` slots (a
/// word and a place for each slot, one of each for an empty table). A build
/// from the list before reads and writes both by an entry's index, so a
/// list whose sizes are others is built whole, as one short of records is.
fn sized_for(count: u32, words: usize, at: usize) -> bool {
    words == count.max(1) as usize && at == words
}

/// Whether the vertex range `[first, first + count)` fits a buffer of `size`
/// bytes at `stride` bytes per vertex. The sum is taken in u64: added in u32,
/// `first + count` wraps, and a wrapped range would hand the GPU a tiny
/// vertex span for a huge draw.
fn vertices_fit(first: u32, count: u32, stride: u64, size: u64) -> bool {
    let last = u64::from(first) + u64::from(count);
    match last.checked_mul(stride) {
        Some(len) => len <= size,
        None => false,
    }
}

/// The render targets a list sets at once at most (D3D12's own limit).
pub(crate) const TARGETS_MOST: usize = 8;

fn set(roots: &mut Vec<Root>, slot: u32, root: Root) {
    let slot = slot as usize;
    if roots.len() <= slot {
        roots.resize(slot + 1, Root::None);
    }
    roots[slot] = root;
}

impl State {
    fn bind_root_if_changed(&mut self, compute: bool, root: usize, set: impl FnOnce()) {
        if self.host_roots[usize::from(compute)] != root {
            set();
            self.host_roots[usize::from(compute)] = root;
            self.sent.begin(compute);
        }
    }

    pub(crate) fn reset(&mut self, pipeline: This) {
        self.reset_with(pipeline, crate::perf_flags::opt_recycled_clean());
    }

    /// [`Self::reset`] with the `LEONIDA_OPT_RECYCLED_CLEAN` switch given:
    /// off, every reset clears, as before the skip.
    fn reset_with(&mut self, pipeline: This, skip_clean: bool) {
        if !std::mem::take(&mut self.recycled_clean) || !skip_clean {
            self.clear();
        }
        self.pipeline = pipeline as usize;
    }

    /// Marks this draw state dirty so the next [`Self::reset`] runs a full
    /// [`Self::clear`] instead of skipping it.
    #[inline]
    pub(crate) fn mark_used(&mut self) {
        self.recycled_clean = false;
    }

    /// Clears this state for `SPARE_STATES` reuse and marks it clean so an
    /// untouched [`Self::reset`] avoids a duplicate [`Self::clear`].
    pub(crate) fn clear_for_recycle(&mut self) {
        self.clear();
        self.recycled_clean = true;
    }

    /// What dropping it and taking `State::default()` did, keeping the
    /// containers' capacity (`crate::host::Reuse`): the dynamic slots given
    /// back first, as [`Drop`] does, then each field in the order of its
    /// declaration, the order they were dropped in (what the slots showed,
    /// `held`, the state's place in the order of lists and the root slots'
    /// copies, goes after the slots).
    pub(crate) fn clear(&mut self) {
        use crate::host::Reuse;
        let State {
            hud_radar_group,
            pipeline,
            heaps,
            graphics,
            compute,
            vertex,
            index,
            targets,
            depth,
            targets_key,
            depth_state,
            targets_noted,
            topology,
            topology_set,
            target_handles,
            depth_handle,
            targets_set,
            target_views,
            targets_sent,
            target_cache,
            depth_view,
            viewports,
            scissors,
            hud_scissors,
            blend,
            stencil,
            depth_bounds,
            quad_mask,
            quad_classed,
            quad_bits,
            ahead,
            alone,
            #[cfg(feature = "diagnostics")]
            quad_unused,
            #[cfg(feature = "diagnostics")]
            views,
            host_pipeline,
            host_roots,
            sent: _,
            host_heaps,
            heap_tables,
            dynamic,
            held,
            held_raw_bufs,
            live,
            seen,
            staged_memo: _,
            transient_tables,
            root_uav_slots,
            table_slots,
            persistent,
            built_pool,
            lent,
            singles,
            list_views,
            chunk_gpus,
            constant_places,
            constant_rows,
            shifts_written,
            byte_views,
            table_const_raw_srv,
            single_stamps,
            constants_once,
            constants_ended,
            constants_promoted,
            in_place_bytes,
            raw_chains,
            lamps_lit,
            tables_gone,
            upload_blocks,
            part,
            scratch,
            memo,
            input_vertex,
            input_index,
            input_copies,
            recycled_clean,
            far_windows_wait,
            unbound_for_rays,
            bare,
        } = self;
        // (Before the slots it names are given back.)
        if shiftcheck::on() {
            shifts_written.done();
        }
        for &(heap, first, n) in dynamic.iter() {
            crate::descriptor::release_dynamic(heap, first, n);
        }
        *hud_radar_group = 0;
        *pipeline = 0;
        *heaps = [0; 2];
        graphics.reuse();
        compute.reuse();
        *vertex = [VertexView::default(); 32];
        *index = IndexView::default();
        targets.reuse();
        *depth = 0;
        *targets_key = 0;
        *depth_state = 0;
        *targets_noted = None;
        *topology = 0;
        *topology_set = false;
        target_handles.reuse();
        *depth_handle = 0;
        *targets_set = false;
        target_views.reuse();
        targets_sent.clear();
        target_cache.clear();
        *depth_view = None;
        viewports.reuse();
        scissors.reuse();
        hud_scissors.reuse();
        *blend = None;
        *stencil = None;
        *depth_bounds = None;
        *quad_mask = None;
        *quad_classed = None;
        *quad_bits = 0;
        *ahead = false;
        alone.clear();
        #[cfg(feature = "diagnostics")]
        {
            *quad_unused = false;
        }
        #[cfg(feature = "diagnostics")]
        views.reuse();
        *host_pipeline = 0;
        *host_roots = [0; 2];
        *host_heaps = [0; 2];
        *heap_tables = [(0, [0; 2], 0); 2];
        dynamic.reuse();
        held.reuse();
        *held_raw_bufs = Default::default();
        live.end();
        seen.clear();
        transient_tables.invalidate();
        root_uav_slots.reuse();
        // (Kept with bounded vectors' room: a list reset forgets them.)
        table_slots.iter_mut().flatten().for_each(SlotTable::forget);
        for (_, mut b) in persistent.drain() {
            b.reuse();
            if built_pool.len() < BUILT_POOL_MOST {
                built_pool.push(b);
            }
        }
        persistent.reuse();
        if let Some(b) = lent.as_mut() {
            b.reuse();
        }
        singles.0 = 0;
        singles.1.reuse();
        list_views.reuse();
        chunk_gpus.reuse();
        constant_places.reuse();
        *constant_rows = 0;
        byte_views.reuse();
        table_const_raw_srv.reuse();
        single_stamps.reuse();
        constants_once.clear();
        constants_ended.clear();
        constants_promoted.clear();
        *in_place_bytes = 0;
        *raw_chains = Default::default();
        *lamps_lit = false;
        *tables_gone = false;
        upload_blocks.reuse();
        *part = 0;
        scratch.clear();
        memo.clear();
        *input_vertex = None;
        *input_index = None;
        input_copies.reuse();
        *recycled_clean = false;
        *far_windows_wait = 0;
        *unbound_for_rays = false;
        *bare = false;
    }

    /// A state that holds nothing, for a closed list ([`State::leaves_to`]).
    pub(crate) fn bare() -> Box<Self> {
        let mut state = Box::<Self>::default();
        state.clear_for_recycle();
        state.bare = true;
        state
    }

    pub(crate) fn is_bare(&self) -> bool {
        self.bare
    }

    /// The list recorded in this state is closed: what has to stand until the
    /// card has run it goes to `bare`, which holds nothing and goes with the
    /// list. That is the view slots it took, the host objects it holds for the
    /// views in them, its place in the order of lists (the staged views its
    /// tables name stay what they show), and whether the slots were given back
    /// already. Every other field serves the recording alone:
    /// - what the title set, what the host list was given, the bits, the memos
    ///   and the tables' lists are read by binds only;
    /// - the host copies some of them count (`memo`, `input_copies`,
    ///   `root_uav_slots`) are held by the host list from their first use on it
    ///   (`crate::shadow::Shadow::refresh`), as `Memo::find` says of its own;
    /// - the list's scratch and upload memory is the host list's, or in the
    ///   title list's `uploads`, which go with the submission.
    pub(crate) fn leaves_to(&mut self, bare: &mut State) {
        debug_assert!(bare.bare && bare.dynamic.is_empty() && bare.held.is_empty() && bare.live.serial() == 0);
        std::mem::swap(&mut self.dynamic, &mut bare.dynamic);
        std::mem::swap(&mut self.held, &mut bare.held);
        std::mem::swap(&mut self.live, &mut bare.live);
        std::mem::swap(&mut self.tables_gone, &mut bare.tables_gone);
    }

    /// The list this state went to the card with has run, or never will: the
    /// state holds nothing again. A bare one stays bare.
    pub(crate) fn has_run(&mut self) {
        if !self.bare || !self.recycled_clean {
            let bare = self.bare;
            self.clear_for_recycle();
            self.bare = bare;
            return;
        }
        // As [`State::clear`] does, in its order: the slots before what they
        // showed.
        for (heap, first, n) in self.dynamic.drain(..) {
            crate::descriptor::release_dynamic(heap, first, n);
        }
        self.held.clear();
        self.live.end();
        self.tables_gone = false;
    }

    /// The list handed `[at, at + len)` out to the title (`list.rs`,
    /// `allocate_upload`).
    pub(crate) fn upload_block(&mut self, at: u64, len: u64) {
        if len > 0 {
            self.upload_blocks.push(UploadBlock { start: at, len, copy: None });
        }
    }

    /// Whether `address` lies in a block the list handed out.
    fn in_upload_block(&self, address: u64) -> bool {
        self.upload_blocks.iter().any(|b| b.start <= address && address - b.start < b.len)
    }

    /// For a root view at `address` inside a block the list handed out:
    /// the buffer of `list`'s upload memory that holds the block's bytes,
    /// the offset of `address` there, its host GPU address and the bytes
    /// of the block from there on. The bytes are filled when the list is
    /// submitted, once per block and host list.
    fn upload_view(&mut self, list: &HostList, address: u64) -> Option<(ID3D12Resource, u64, u64, u64)> {
        let block = self.upload_blocks.iter_mut().find(|b| b.start <= address && address - b.start < b.len)?;
        if block.copy.is_none() {
            let (buffer, offset, gpu, to) = list.scratch_view(block.len)?;
            list.defer_fill(to, block.start as *const u8, block.len as usize, crate::host::StepFrom::FillUpload);
            block.copy = Some((buffer.to_owned(), offset, gpu));
        }
        let (buffer, offset, gpu) = block.copy.as_ref()?;
        let into = address - block.start;
        #[cfg(feature = "diagnostics")]
        {
            UPLOAD_VIEWS[0].fetch_add(1, Ordering::Relaxed);
            UPLOAD_VIEWS[1].fetch_add(block.len - into, Ordering::Relaxed);
        }
        Some((buffer.clone(), offset + into, gpu + into, block.len - into))
    }

    /// The title's topology; console-only ones become host lists (see
    /// [`crate::primitive`]).
    fn cache_topology(&mut self, topology: u32) -> bool {
        if self.topology_set && self.topology == topology {
            return false;
        }
        self.topology = topology;
        self.topology_set = true;
        true
    }

    pub(crate) fn set_topology(&mut self, list: &HostList, topology: u32) {
        if self.cache_topology(topology) {
            emit_topology(list, topology);
        }
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: This) {
        self.pipeline = pipeline as usize;
        // A pipeline set puts its own sample mask back on the four pixels of
        // the quad.
        #[cfg(feature = "diagnostics")]
        if std::mem::take(&mut self.quad_unused) {
            quad_count(QuadN::ResetUnused, 1);
        }
        self.quad_mask = None;
        self.quad_classed = None;
    }

    /// The title's quad sample mask (slot 142, vt+0x470): sixteen bits of
    /// sample enables for each pixel of a 2 x 2 quad, from the low bits up the
    /// pixels at (x even, y even), (x odd, y even), (x even, y odd) and (x odd,
    /// y odd) of the window. In place of the pipeline's sample mask until the
    /// next pipeline set. (The order of the four is inferred from the
    /// hardware's layout of these masks, not read in code.)
    pub(crate) fn set_quad_mask(&mut self, mask: u64) {
        self.quad_mask = Some(mask);
        self.quad_classed = None;
        #[cfg(feature = "diagnostics")]
        {
            quad_count(QuadN::Set, 1);
            if mask != u64::MAX {
                quad_count(QuadN::SetOther, 1);
                self.quad_unused = true;
            }
            quad_value_seen(mask);
        }
    }

    /// What the quad sample mask does to a draw with `p`.
    fn quad_class(&mut self, p: &HostPipeline) -> Quad {
        let Some(mask) = self.quad_mask else {
            return Quad::Whole;
        };
        // The mask and the pipeline's samples and sample mask say it all: kept
        // until the title sets either.
        let key = std::ptr::from_ref(p) as usize;
        if let Some((k, class)) = self.quad_classed
            && k == key
        {
            return class;
        }
        let class = Self::quad_class_of(mask, p);
        self.quad_classed = Some((key, class));
        class
    }

    fn quad_class_of(mask: u64, p: &HostPipeline) -> Quad {
        // Only the target's samples count: bit 0 alone for one sample.
        let all = if p.samples >= 16 { 0xffff } else { (1u32 << p.samples) - 1 };
        let fields = [0, 1, 2, 3].map(|i| (mask >> (16 * i)) as u32 & all);
        if fields.iter().all(|&f| f == p.sample_mask & all) {
            return Quad::Whole;
        }
        let pixels = fields.iter().enumerate().fold(0, |b, (i, &f)| b | u32::from(f != 0) << i);
        Quad::Pixels(pixels, fields.iter().any(|&f| f != 0 && f != all))
    }

    /// A draw with the bound pipeline whose quad sample mask enables no pixel
    /// and whose first stage stores nothing: it is not recorded (no pixel of
    /// it exists, and its vertices leave nothing behind). Nor is a nearly
    /// invisible one whose variant is not made yet ([`Self::faint_unmade`]).
    fn masked_out(&mut self, list: &HostList) -> bool {
        if self.quad_mask.is_none() {
            return false;
        }
        let Some(p) = self.draw_pipeline() else {
            return false;
        };
        let out = matches!(self.quad_class(p), Quad::Pixels(0, _))
            && !p.stages.first().is_some_and(|s| s.translated().stores || s.translated().stores_images);
        #[cfg(feature = "diagnostics")]
        if out {
            quad_count(QuadN::Skipped, 1);
            self.quad_used();
        }
        out || self.faint_unmade(p) && {
            self.binds_ahead(list, p);
            true
        }
    }

    /// Sets the pipeline of the draw or dispatch being prepared where the list has another: `p`'s, or `raw` in its place.
    /// False: its draw is left out for now ([`sets_pipeline`]).
    #[inline]
    fn sets_for(
        &mut self,
        list: &HostList,
        p: &HostPipeline,
        raw: Option<&windows::Win32::Graphics::Direct3D12::ID3D12PipelineState>,
        compute: bool,
    ) -> bool {
        let pso = raw.unwrap_or(&p.pso);
        // By host object: a title pipeline released and another made at its
        // address is another host pipeline (the list keeps the old one).
        if self.host_pipeline == pso.as_raw() as usize {
            return true;
        }
        // (An empty draw is needed by nobody yet.)
        let may_go_without = || {
            self.ahead || !compute && crate::pipeline::may_go_without(self.pipeline as This, || self.at_render_size())
        };
        if !sets_pipeline(list, p, pso, raw.is_none(), may_go_without) {
            return false;
        }
        self.host_pipeline = pso.as_raw() as usize;
        true
    }

    /// Has the first use of `p`, whose nearly invisible draw is left out, in this list: its variant is asked for behind it
    /// (`crate::pipeline::apart`). All is set as for the draw, and a draw of nothing recorded: the driver does a part of a
    /// first use where the list is sent, and only for a list that draws.
    #[cold]
    #[inline(never)]
    fn binds_ahead(&mut self, list: &HostList, p: &HostPipeline) {
        if !crate::pipeline::apart::binds_ahead(p) {
            return;
        }
        self.ahead = true;
        let ready = self.prepare_for(list, false, p.mesh);
        self.ahead = false;
        if !ready {
            return;
        }
        let held = list.list.twins_held();
        // SAFETY: an open list with everything set.
        unsafe {
            if p.mesh {
                list.list.DispatchMesh(0, 1, 1);
            } else {
                list.list.DrawInstanced(0, 0, 0, 0);
            }
        }
        // (As behind the title's draws.)
        if held {
            list.list.twins_held_on();
        }
    }

    /// With `LEONIDA_LAMP_SHADOW_MAPS=0`: whether the draw about to be recorded goes into a lamp's shadow map; with
    /// `LEONIDA_SHADOW_MAPS=0`, into any light's. It is left out then, and the view it would have drawn into cleared to
    /// what says that nothing is in the way, once for each time the title sets it (`crate::lamp_maps`).
    #[inline]
    fn into_a_lamps_map(&mut self, list: &HostList) -> bool {
        crate::lamp_maps::left_out() && self.lamps_map_left(list)
    }

    #[cold]
    fn lamps_map_left(&mut self, list: &HostList) -> bool {
        let Some(record) = self.depth_view.filter(|_| self.depth != 0) else { return false };
        let pixel = crate::pipeline::pixel_program(self.pipeline as This);
        let nearer_wins = || crate::pipeline::nearer_wins(self.pipeline as This);
        let farther_wins = || crate::pipeline::farther_wins(self.pipeline as This);
        if !crate::lamp_maps::takes_draw(record.resource, self.targets.len(), nearer_wins, farther_wins, pixel) {
            return false;
        }
        if !self.lamps_lit
            && self.depth_state == DEPTH_WRITE
            && let Some(map) = crate::resource::host_resource(record.resource)
        {
            crate::list::uses(list, record.resource, DEPTH_WRITE);
            crate::lamp_maps::clear(list, map, record.depth_desc());
            self.lamps_lit = true;
        }
        true
    }

    /// With the same switch: whether `p`, about to be dispatched, copies one lamp's shadow map into another.
    fn fills_a_lamps_map(&self, p: &HostPipeline) -> bool {
        crate::lamp_maps::left_out()
            && p.stages.first().and_then(|s| self.map_filled_by(&s.shader.hash)).is_some_and(crate::lamp_maps::takes_copy)
    }

    /// The lamp's shadow map a dispatch of `program` writes with the tables bound: the second view of its first table,
    /// where it is the program that copies one such map into another (`crate::lamp_maps`).
    fn map_filled_by(&self, program: &str) -> Option<This> {
        if program != crate::lamp_maps::COPY {
            return None;
        }
        let &Root::Table(table) = self.roots_ref(true).first()? else { return None };
        match crate::descriptor::view(table + 32)? {
            crate::descriptor::View::Unordered(into, ..) => {
                Some(into as This).filter(|&into| crate::resource::map_of(into).is_some_and(|map| map.of_a_lamp()))
            }
            _ => None,
        }
    }

    /// A draw whose quad sample mask enables one pixel of the quad and whose
    /// mask variant is not made yet (`crate::pipeline::quad_pipeline`, which
    /// queues it), with a first stage that stores nothing: left out for those
    /// frames. Such a mask is a screen-door fade near its invisible end (a
    /// character appearing, still in the pose before its animation; a level
    /// of detail going). Drawn whole, as the other masks are meanwhile, it
    /// flashes opaque for some frames, which an upscaler or frame generation
    /// then smears into a ghost. `LEONIDA_FAINT_FADE=0`: drawn whole, and so is one whose variant
    /// was refused: none comes, and what stays so faint would never be seen ([`variant_awaited`]).
    fn faint_unmade(&mut self, p: &HostPipeline) -> bool {
        if !faint_fade() {
            return false;
        }
        let Quad::Pixels(pixels, _) = self.quad_class(p) else {
            return false;
        };
        let stores = p.stages.first().is_some_and(|s| s.translated().stores || s.translated().stores_images);
        faint(pixels.count_ones(), stores)
            && variant_awaited(self.pipeline as This, &p.first_bind, |v| v.rects == p.rects && v.mesh == p.mesh)
    }

    /// The host pipeline a draw with `p`, the bound pipeline's, runs with:
    /// its quad mask variant (`crate::pipeline::quad_pipeline`) when the quad
    /// sample mask leaves out pixels of the quad, with their bits for its
    /// pixel stage; `p` itself otherwise, and while the variant is being made
    /// or when it cannot be (drawn whole, as without the mask).
    fn quad_pipeline<'p>(&mut self, p: &'p HostPipeline) -> &'p HostPipeline {
        #[cfg(feature = "diagnostics")]
        if self.quad_mask.is_some() {
            self.quad_used();
        }
        let Quad::Pixels(pixels, _partial) = self.quad_class(p) else {
            return p;
        };
        #[cfg(feature = "diagnostics")]
        {
            quad_count(QuadN::Pixels0 as usize + pixels.count_ones() as usize, 1);
            if _partial {
                quad_count(QuadN::Partial, 1);
            }
        }
        match crate::pipeline::quad_pipeline(self.pipeline as This, &p.first_bind) {
            // (the same geometry stage, or none, as the draw was checked for)
            Some(v) if v.rects == p.rects && v.mesh == p.mesh => {
                #[cfg(feature = "diagnostics")]
                quad_count(QuadN::Variant, 1);
                self.quad_bits = pixels;
                v
            }
            _ => {
                #[cfg(feature = "diagnostics")]
                quad_count(QuadN::Whole, 1);
                p
            }
        }
    }

    /// Diagnostics: a draw used the quad sample mask set last.
    #[cfg(feature = "diagnostics")]
    fn quad_used(&mut self) {
        if std::mem::take(&mut self.quad_unused) {
            quad_count(QuadN::UsedSets, 1);
        }
    }

    pub(crate) fn set_heaps(&mut self, heaps: &[This]) {
        self.heaps = [0; 2];
        self.heap_tables = Default::default();
        for &h in heaps {
            if !h.is_null() {
                let samplers = crate::descriptor::heap(h).samplers();
                self.heaps[usize::from(samplers)] = h as usize;
            }
        }
    }

    fn roots(&mut self, compute: bool) -> &mut Vec<Root> {
        if compute {
            &mut self.compute
        } else {
            &mut self.graphics
        }
    }

    /// The title binds the view table at `handle` at root parameter `slot`:
    /// the slot takes what describes it (`crate::tablefill`). A table the
    /// thread has just filled is a new table with that fill's layout,
    /// whatever the slot had. With no fill before it, the address the slot
    /// had last is the table it had (the title binds a table again with no
    /// fill only within the list it filled it in) and nothing changes;
    /// another address is a persistent table's or nothing described it,
    /// and a slot nothing described asks again at its next bind (the
    /// persistent tables are read once the title has made them).
    pub(crate) fn set_table(&mut self, compute: bool, slot: u32, handle: u64) {
        let slots = &mut self.table_slots[usize::from(compute)];
        let s = slot as usize;
        if slots.len() <= s {
            slots.resize_with(s + 1, SlotTable::default);
        }
        let at = &mut slots[s];
        crate::phasework::count(crate::phasework::Count::SameTable, u32::from(at.table == handle));
        if let Some(layout) = crate::tablefill::noted(handle) {
            if crate::perf_flags::tables_by_layout() {
                let other = at.turn_to(layout, crate::perf_flags::layouts_kept());
                crate::phasework::count(crate::phasework::Count::LayoutKept, u32::from(other));
                if crate::phasework::counting() {
                    let kept = other || at.built.made && at.built.layout == layout;
                    at.look_back(layout, kept);
                }
            }
            // (Whether the list of the fill before stands: a build from it.)
            at.built.prior = at.built.made;
            (at.table, at.described, at.built.made) = (handle, Described::Transient(layout), false);
        } else if at.table != handle || at.described == Described::None {
            (at.table, at.described, at.built.made) = (handle, crate::tablefill::unfilled(handle), false);
        }
        set(self.roots(compute), slot, Root::Table(handle));
    }

    pub(crate) fn set_view(&mut self, compute: bool, slot: u32, address: u64, size: u64) {
        set(self.roots(compute), slot, Root::View(address, size));
    }

    pub(crate) fn set_constants(&mut self, compute: bool, slot: u32, values: &[u32], offset: u32) {
        let roots = self.roots(compute);
        let s = slot as usize;
        if !matches!(roots.get(s), Some(Root::Constants(_))) {
            set(roots, slot, Root::Constants(Vec::new()));
        }
        if let Root::Constants(c) = &mut roots[s] {
            let end = offset as usize + values.len();
            if c.len() < end {
                c.resize(end, 0);
            }
            c[offset as usize..end].copy_from_slice(values);
        }
    }

    pub(crate) fn set_vertex_buffers(&mut self, start: u32, views: &[VertexView]) {
        self.input_vertex = None;
        for (i, v) in views.iter().enumerate() {
            if let Some(slot) = self.vertex.get_mut(start as usize + i) {
                *slot = *v;
            }
        }
    }

    pub(crate) fn clear_vertex_buffers(&mut self, start: u32, count: u32) {
        self.input_vertex = None;
        for slot in self.vertex.iter_mut().skip(start as usize).take(count as usize) {
            *slot = VertexView::default();
        }
    }

    pub(crate) fn set_index_buffer(&mut self, view: Option<&IndexView>) {
        self.input_index = None;
        self.index = view.copied().unwrap_or_default();
    }

    /// Render targets and depth, set on the host list at once.
    pub(crate) fn set_targets(&mut self, list: &HostList, handles: &[u64], depth: u64) {
        if crate::host::host().is_none() {
            return;
        }
        let mut few = [None; TARGETS_MOST];
        let more: Vec<Option<crate::descriptor::RtvRecord>>;
        let views = match few.get_mut(..handles.len()) {
            Some(few) => {
                few.iter_mut().zip(handles).for_each(|(view, &h)| *view = crate::descriptor::rtv_record(h));
                &*few
            }
            None => {
                more = handles.iter().map(|&h| crate::descriptor::rtv_record(h)).collect();
                &more
            }
        };
        self.set_viewed_targets(list, handles, views, depth, crate::descriptor::dsv_record(depth));
    }

    /// [`State::set_targets`] of handles whose views were read before: `views`
    /// has the view at each handle, `depth_view` the one at `depth`.
    pub(crate) fn set_viewed_targets(
        &mut self,
        list: &HostList,
        handles: &[u64],
        views: &[Option<crate::descriptor::RtvRecord>],
        depth: u64,
        depth_view: Option<crate::descriptor::RtvRecord>,
    ) {
        if crate::host::host().is_none() {
            return;
        }
        let unchanged = self.targets_unchanged(list, views, depth_view.as_ref());
        self.target_handles.clear();
        self.target_handles.extend_from_slice(handles);
        self.depth_handle = depth;
        if unchanged {
            // The views and their host textures are what the list has: the
            // state's views stand (equal), the uses are noted again at the
            // next draw as after a set.
            omdedup::count_skipped();
            self.targets_noted = None;
            if self.depth_view.is_some_and(|record| crate::resource::depth_and_unordered(record.resource)) {
                crate::resource::DEPTH_UNORDERED[1].fetch_add(1, Ordering::Relaxed);
            }
            #[cfg(feature = "diagnostics")]
            for record in self.target_views.iter().chain(&self.depth_view) {
                if crate::resource::host_resource(record.resource).is_some() {
                    crate::capture::note_target(record.resource);
                }
            }
            return;
        }
        self.targets_set = true;
        self.target_views.clear();
        for (h, view) in handles.iter().zip(views) {
            match view {
                Some(record) => self.target_views.push(*record),
                None => once!(
                    handle = format_args!("{h:#x}"),
                    "render target: no recorded view"
                ),
            }
        }
        self.depth_view = depth_view;
        if self.depth_view.is_some_and(|record| crate::resource::depth_and_unordered(record.resource)) {
            crate::resource::DEPTH_UNORDERED[1].fetch_add(1, Ordering::Relaxed);
        }
        self.targets_viewed(list);
    }

    /// With `LEONIDA_TARGETS_DEDUP`, whether the views `handles` and `depth`
    /// name now are what the state set last on `list`, of the same host
    /// textures ([`omdedup`]): then the set is not passed on, and what the
    /// state keeps of the targets stands (the handles too: the views they
    /// name are the same). Not with DLSS Ray Reconstruction's watch of the
    /// G-buffer, which sees every set.
    fn targets_unchanged(
        &mut self,
        list: &HostList,
        named: &[Option<crate::descriptor::RtvRecord>],
        depth_view: Option<&crate::descriptor::RtvRecord>,
    ) -> bool {
        if !omdedup::on() || !self.targets_set || named.len() > TARGETS_MOST || crate::rr::gbuffer::watching() {
            return false;
        }
        let mut views = [None; TARGETS_MOST];
        let mut n = 0;
        for view in named.iter().filter(|view| view.is_some()) {
            views[n] = *view;
            n += 1;
        }
        let views = &views[..n];
        let host_of = |record: &crate::descriptor::RtvRecord| {
            crate::resource::host_resource(record.resource).map_or(0, |t| t.as_raw() as usize)
        };
        omdedup::unchanged(
            &self.targets_sent,
            self.targets_set,
            omdedup::list_key(list),
            &self.target_views,
            self.depth_view.as_ref(),
            views,
            depth_view,
            views.iter().map(|v| v.as_ref().map_or(0, host_of)),
            depth_view.map_or(0, host_of),
        )
    }

    /// The targets the title set last, set on `list`: host views of the
    /// views its handles named then.
    fn targets_viewed(&mut self, list: &HostList) {
        let Some(host) = crate::host::host() else {
            return;
        };
        #[cfg(feature = "diagnostics")]
        CELLS_READ.with(|c| c.set((0, 0, 0)));
        self.targets_noted = None;
        self.lamps_lit = false;
        self.targets.clear();
        // (Noted for a thread of ours, the views are made by that thread.)
        let mut noted = list.list.noting().then(crate::deferrec::TargetSet::default);
        let mut rtvs = std::mem::take(&mut self.scratch.rtvs);
        rtvs.clear();
        // The views kept by the state (`LEONIDA_TARGET_VIEW_CACHE`), else made
        // in the thread's own slots.
        let cache = noted.is_none() && targetviews::on();
        if cache {
            self.target_cache.begin();
        }
        let target_cache = &mut self.target_cache;
        let mut rtv = |slot: u32, texture: Option<&ID3D12Resource>, desc: Option<&D3D12_RENDER_TARGET_VIEW_DESC>| {
            cache
                .then(|| target_cache.rtv(host, texture, desc))
                .flatten()
                .unwrap_or_else(|| host.rtv(slot, texture, desc))
        };
        // DLSS Ray Reconstruction finds the G-buffer by its targets' formats
        // (`crate::rr::gbuffer`): slot by slot, as bound.
        let watch_gbuffer = crate::rr::gbuffer::watching();
        let mut gbuffer = ([0u32; 9], [0usize; 8]);
        self.targets_sent.list = Some(omdedup::list_key(list));
        self.targets_sent.hosts.clear();
        self.targets_sent.depth_host = 0;
        omdedup::count_set();
        for record in &self.target_views {
            let host_texture = crate::resource::host_resource(record.resource);
            self.targets_sent.hosts.push(host_texture.map_or(0, |t| t.as_raw() as usize));
            let Some(texture) = host_texture else {
                // A typed null view (or a target without a host copy) still
                // takes its slot: left out, the next live target would move
                // into it and the pixel shader's outputs reach the wrong
                // targets.
                // shortcut: a view without a description or a format has no
                // null view to stand for it and is left out, as before.
                let null = record
                    .desc()
                    .filter(|d| d.Format.0 != 0 && d.ViewDimension.0 != 0);
                if let Some(desc) = null {
                    match &mut noted {
                        Some(set) => set.colours.push((None, Some(desc))),
                        None => rtvs.push(rtv(rtvs.len() as u32, None, Some(&desc))),
                    }
                }
                continue;
            };
            self.targets.push(record.resource as usize);
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(record.resource);
            if watch_gbuffer {
                let slot = match &noted {
                    Some(set) => set.colours.len(),
                    None => rtvs.len(),
                };
                if let Some(format) = gbuffer.0.get_mut(slot) {
                    // SAFETY: a live host texture.
                    *format = record.desc().map(|d| d.Format).filter(|f| f.0 != 0).unwrap_or_else(|| unsafe { texture.GetDesc() }.Format).0 as u32;
                    gbuffer.1[slot] = record.resource as usize;
                }
            }
            match &mut noted {
                Some(set) => set.colours.push((Some(texture.clone()), record.desc())),
                None => rtvs.push(rtv(rtvs.len() as u32, Some(texture), record.desc().as_ref())),
            }
        }
        self.depth = 0;
        self.depth_state = DEPTH_WRITE;
        let dsv = self.depth_view.and_then(|record| {
            let texture = crate::resource::host_resource(record.resource)?;
            self.targets_sent.depth_host = texture.as_raw() as usize;
            self.depth = record.resource as usize;
            self.depth_state = depth_state(texture, record.depth_desc().as_ref());
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(record.resource);
            if let Some(set) = &mut noted {
                set.depth = Some((texture.clone(), record.depth_desc()));
                return None;
            }
            let desc = record.depth_desc();
            Some(
                cache
                    .then(|| self.target_cache.dsv(host, texture, desc.as_ref()))
                    .flatten()
                    .unwrap_or_else(|| host.dsv(texture, desc.as_ref())),
            )
        });
        if watch_gbuffer {
            gbuffer.0[8] = u32::from(self.depth != 0);
            crate::rr::gbuffer::targets_bound(&gbuffer.0, &gbuffer.1);
        }
        self.targets_key = self.targets.iter().fold(self.depth as u64, |key, &t| key.rotate_left(17) ^ t as u64) << 2 | 2;
        if let Some(set) = noted {
            list.list.targets(set);
            self.scratch.rtvs = rtvs;
            return;
        }
        // SAFETY: an open list; the views were just made.
        unsafe {
            list.list.OMSetRenderTargets(
                rtvs.len() as u32,
                (!rtvs.is_empty()).then_some(rtvs.as_ptr()),
                false,
                dsv.as_ref().map(std::ptr::from_ref),
            )
        };
        self.scratch.rtvs = rtvs;
    }

    /// The bound targets for a zone's name (`crate::cardzones`): the size
    /// of the first one's texture (the depth texture's with none), and how
    /// many there are.
    fn targets_name(&self) -> std::borrow::Cow<'static, str> {
        let first = self.targets.first().copied().or((self.depth != 0).then_some(self.depth));
        let Some(texture) = first.and_then(|t| crate::resource::host_resource(t as crate::object::This)) else {
            return "draws, no target".into();
        };
        // SAFETY: a live host texture.
        let desc = unsafe { texture.GetDesc() };
        let depth = if self.depth != 0 { " and depth" } else { "" };
        match self.targets.len() {
            0 => format!("draws {}x{}, depth only", desc.Width, desc.Height).into(),
            1 => format!("draws {}x{}, 1 target{depth}", desc.Width, desc.Height).into(),
            n => format!("draws {}x{}, {n} targets{depth}", desc.Width, desc.Height).into(),
        }
    }

    /// Viewports, scissors, the blend factor and the stencil reference: set
    /// on the host list at once, and kept for [`State::replay`].
    fn cache_viewports(&mut self, viewports: &[D3D12_VIEWPORT]) -> bool {
        if !self.viewports.is_empty() && viewports_eq(&self.viewports, viewports) {
            return false;
        }
        self.viewports.clear();
        self.viewports.extend_from_slice(viewports);
        true
    }

    pub(crate) fn set_viewports(&mut self, list: &HostList, viewports: &[D3D12_VIEWPORT]) {
        if self.cache_viewports(viewports) {
            crate::draw::viewports(list, viewports);
        }
    }

    fn cache_scissors(&mut self, rects: &[RECT]) -> bool {
        if !self.scissors.is_empty() && rects_eq(&self.scissors, rects) {
            return false;
        }
        self.scissors.clear();
        self.scissors.extend_from_slice(rects);
        true
    }

    pub(crate) fn set_scissors(&mut self, list: &HostList, rects: &[RECT]) {
        if self.cache_scissors(rects) {
            crate::draw::scissors(list, rects);
        }
    }

    fn cache_blend_factor(&mut self, factor: Option<&[f32; 4]>) -> bool {
        if let (Some(prev), Some(next)) = (self.blend, factor)
            && f32_array_eq(&prev, next)
        {
            return false;
        }
        self.blend = factor.copied();
        true
    }

    pub(crate) fn set_blend_factor(&mut self, list: &HostList, factor: Option<&[f32; 4]>) {
        if self.cache_blend_factor(factor) {
            crate::draw::blend_factor(list, factor);
        }
    }

    fn cache_stencil_ref(&mut self, reference: u32) -> bool {
        if self.stencil == Some(reference) {
            return false;
        }
        self.stencil = Some(reference);
        true
    }

    pub(crate) fn set_stencil_ref(&mut self, list: &HostList, reference: u32) {
        if self.cache_stencil_ref(reference) {
            crate::draw::stencil_ref(list, reference);
        }
    }

    fn cache_depth_bounds(&mut self, min: f32, max: f32) -> bool {
        if let Some(prev) = self.depth_bounds
            && f32_array_eq(&prev, &[min, max])
        {
            return false;
        }
        self.depth_bounds = Some([min, max]);
        true
    }

    pub(crate) fn set_depth_bounds(&mut self, list: &HostList, min: f32, max: f32) {
        if self.cache_depth_bounds(min, max) {
            crate::draw::depth_bounds(list, min, max);
        }
    }

    /// Work of the layer's recorded on the host list set its own compute root signature and
    /// pipeline (`crate::rt`): the next dispatch sets the title's again.
    pub(crate) fn host_compute_lost(&mut self) {
        self.far_windows_wait = 0;
        self.host_pipeline = 0;
        self.host_roots[1] = 0;
    }

    /// `list` is a new host list that continues the title's list (it was
    /// cut at a wait for a memory value, `crate::list::cut`): a new host
    /// list has nothing set, so what the title set so far is set again.
    /// The pipeline, the root signatures and the heaps are set by the next
    /// draw or dispatch (`bind`, which is told here that the host list has
    /// none); root arguments, vertex and index buffers are set by every
    /// draw anyway. The dynamic descriptor slots and the lists that name
    /// them stay: the parts before the cut have not run yet, and they are
    /// given back when the title's list has run or is reset.
    pub(crate) fn replay(&mut self, list: &HostList) {
        self.mark_used();
        crate::cardzones::own(list, crate::cardzones::START);
        self.part += 1;
        for block in &mut self.upload_blocks {
            block.copy = None;
        }
        self.set_again(list);
    }

    /// Something not of ours recorded into `list` and left it in a state of
    /// its own (NGX, `crate::dlss`): as for a new list ([`Self::replay`]),
    /// the next draw or dispatch sets the heaps, root signatures and
    /// pipeline, and the fixed-function state the title set is set again.
    pub(crate) fn after_foreign(&mut self, list: &HostList) {
        self.set_again(list);
    }

    fn set_again(&mut self, list: &HostList) {
        self.far_windows_wait = 0;
        self.host_pipeline = 0;
        self.host_roots = [0; 2];
        self.host_heaps = [0; 2];
        self.input_vertex = None;
        self.input_index = None;
        if self.targets_set {
            self.targets_viewed(list);
        } else {
            // The title set none: none of ours stays set (the depth target
            // of the pass that draws a twin into its depth plane).
            list.list.targets(crate::deferrec::TargetSet::default());
        }
        if self.topology_set {
            emit_topology(list, self.topology);
        }
        if !self.viewports.is_empty() {
            crate::draw::viewports(list, &self.viewports);
        }
        if !self.scissors.is_empty() {
            crate::draw::scissors(list, &self.scissors);
        }
        if let Some(factor) = self.blend {
            crate::draw::blend_factor(list, Some(&factor));
        }
        if let Some(reference) = self.stencil {
            crate::draw::stencil_ref(list, reference);
        }
        if let Some([min, max]) = self.depth_bounds {
            crate::draw::depth_bounds(list, min, max);
        }
    }

    /// The user-data value of a root argument, as translated shaders read
    /// it: a table's byte offset in its heap, a constant's value.
    fn user_value(&self, compute: bool, slot: u8, root: RootType, dword: u32) -> u32 {
        match (self.roots_ref(compute).get(usize::from(slot)), root) {
            (Some(Root::Table(handle)), RootType::Table) => match self.heap_of(*handle) {
                Some(heap) => (handle - heap.start) as u32,
                None => {
                    once!(
                        handle = format_args!("{handle:#x}"),
                        "descriptor table: outside the bound heaps, read as 0"
                    );
                    0
                }
            },
            (Some(Root::Constants(c)), RootType::Constants) => {
                c.get(dword as usize).copied().unwrap_or(0)
            }
            // The host's own ([`Self::host_word`]): no root argument.
            (_, RootType::Other(_)) => 0,
            _ => {
                once!(
                    slot,
                    ?root,
                    "root argument: a shader reads one the title did not set, it reads 0"
                );
                0
            }
        }
    }

    /// The title address of the ray-tracing structure the view at dword `dword` of the
    /// descriptor table of root parameter `slot` names (`crate::bvh::structure_view`).
    fn structure_view_address(&self, compute: bool, slot: u8, dword: u32) -> Option<u64> {
        let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(slot)) else {
            return None;
        };
        crate::descriptor::view(table + u64::from(dword) * 4).as_ref().and_then(crate::bvh::structure_view)
    }

    /// A user-data dword the host computes for a translated shader
    /// (`leonida_shader::emit::USER_MEMORY_BASE`, `USER_VIEW_ADDRESS`).
    fn host_word(
        &self,
        compute: bool,
        kind: u32,
        slot: u8,
        dword: u32,
        memory: Option<&crate::memory::Ready>,
    ) -> u32 {
        use leonida_shader::emit::{
            USER_GROUP_BASE, USER_MEMORY_BASE, USER_QUAD_MASK, USER_VIEW_ADDRESS, USER_VIEW_BIAS,
            USER_ZERO,
        };
        // Set between the parts of a large dispatch (`group_base`).
        if kind == USER_GROUP_BASE {
            return 0;
        }
        // Added to the row of every other user-data read (`USER_ZERO`).
        if kind == USER_ZERO {
            return 0;
        }
        // The pixels of the quad the draw enables ([`State::quad_pipeline`]).
        if kind == USER_QUAD_MASK {
            return self.quad_bits;
        }
        if kind == leonida_shader::emit::USER_CONSTANT_ROWS {
            return self.constant_rows;
        }
        if kind == USER_MEMORY_BASE {
            return memory.map_or(0, |m| m.base);
        }
        if kind == USER_VIEW_BIAS {
            // ([`view_bias`]; a bind takes it with the list's memo,
            // `State::bind`.)
            return view_bias(self.roots_ref(compute), &self.upload_blocks, slot, |a| {
                crate::descriptor::host::find_in_list(a, 1).map(|s| bias_in(&s, a))
            });
        }
        if kind.wrapping_sub(leonida_shader::emit::sites::USER_RTAS) < u32::from(leonida_shader::emit::sites::RTAS_VIEWS) {
            // The host structure view a ray query traces (`bind` binds it); the shader
            // does not read the dword.
            return 0;
        }
        if kind != USER_VIEW_ADDRESS && kind != USER_VIEW_ADDRESS + 1 {
            once!(kind, "host value: a shader reads one this build does not know, it reads 0");
            return 0;
        }
        // The title address of the buffer view at that dword of the table,
        // or of the ray-tracing structure a view names (the passes that walk
        // structures read the view's address dwords as numbers).
        let view = match self.roots_ref(compute).get(usize::from(slot)) {
            Some(&Root::Table(table)) => crate::descriptor::view(table + u64::from(dword) * 4),
            _ => None,
        };
        let address = view
            .as_ref()
            .and_then(|view| {
                crate::descriptor::host::buffer_range(view)
                    .map(|range| range.0)
                    .or_else(|| crate::bvh::structure_view(view))
            })
            .unwrap_or(0);
        if address == 0 {
            once!(slot, dword, view = ?view, "buffer view address: a shader takes it of a view that is not there, it reads 0");
        }
        if kind == USER_VIEW_ADDRESS {
            address as u32
        } else {
            (address >> 32) as u32
        }
    }

    /// For a shader that reads title memory by address
    /// ([`crate::memory`]): its directory, fault notes and view slots,
    /// with the pages of the root views the list has set made ready.
    fn memory_ready(
        &mut self,
        list: &HostList,
        compute: bool,
        writes: bool,
    ) -> Option<crate::memory::Ready> {
        let heap = match self.heaps[0] {
            0 => None,
            h => crate::descriptor::heap(h as This).host(),
        }?;
        let mut addresses = std::mem::take(&mut self.scratch.addresses);
        let mut constants = std::mem::take(&mut self.scratch.constants);
        addresses.clear();
        constants.clear();
        for root in self.roots_ref(compute) {
            match root {
                Root::View(address, _) => addresses.push(*address),
                Root::Constants(values) => constants.extend_from_slice(values),
                _ => {}
            }
        }
        let ready = crate::memory::ready(list, heap, &addresses, &constants, writes);
        self.scratch.addresses = addresses;
        self.scratch.constants = constants;
        ready
    }

    /// A program that reads the hair's tables is dispatched: its descriptor
    /// table names them at `views_at` (`crate::hairtables`).
    #[cold]
    fn note_hair_tables(&self, views_at: crate::hairtables::ViewsAt) {
        let Some(&Root::Table(first)) = self.compute.first() else { return };
        crate::hairtables::note_with(|| {
            views_at.map(|at| {
                let handle = first.checked_add(at?)?;
                self.heap_of(handle)?;
                crate::descriptor::view(handle)
            })
        });
    }

    /// The bound heap holding `handle`.
    fn heap_of(&self, handle: u64) -> Option<&'static crate::descriptor::Heap> {
        self.heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| h.index(handle).is_some())
    }

    /// With `LEONIDA_RR_HIT_DISTANCE` (`crate::rr::hit::armed`), a program that gathers the title's
    /// reflections is bound for a dispatch: how far their rays went is copied from the texture it
    /// reads for DLSS Ray Reconstruction, ahead of the dispatch on `list`. A program that is none
    /// of these costs the comparison of its stages' fingerprints.
    fn observe_rr_hit(&self, list: &HostList, p: &HostPipeline) {
        let Some(source) = p.stages.iter().find_map(|s| crate::rr::hit::Source::of(&s.shader.hash)) else { return };
        // (Memory the title placed is followed where a texture the host writes lies there.)
        let texture = self.rr_view(crate::rr::hit::VIEW).and_then(|view| {
            match crate::descriptor::host::placed_texture(&view).unwrap_or(view) {
                View::Shader(resource, _) => Some(resource),
                _ => None,
            }
        });
        let constants = match self.rr_view(crate::rr::hit::CONSTANTS) {
            Some(View::Constant(address, bytes)) => Some((address, bytes)),
            _ => None,
        };
        crate::rr::hit::keep(list, source, texture, constants);
    }

    /// With `LEONIDA_RR_WATER` (`crate::rr::water::armed`), the title's ray pass for water is bound
    /// for a dispatch: the two textures it reads are copied for DLSS Ray Reconstruction's guides,
    /// ahead of the dispatch on `list`.
    fn observe_rr_water(&self, list: &HostList, p: &HostPipeline) {
        if !p.stages.iter().any(|s| crate::rr::water::PREPASSES.contains(&s.shader.hash.as_str())) {
            return;
        }
        // The first level and plane of a whole texture; not a view of memory the title placed.
        let texture = |at| match self.rr_view(at)? {
            View::Shader(resource, None) => Some(resource),
            View::Shader(resource, Some(d))
                if d[1] == D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32 && d[4] == 0 && d[6] == 0 =>
            {
                Some(resource)
            }
            _ => None,
        };
        let bound = texture(crate::rr::water::SURFACE).zip(texture(crate::rr::water::DEPTH));
        crate::rr::water::keep(list, bound.map(|(surface, depth)| [surface, depth]));
    }

    /// In a frame whose reflections go raw (`crate::rr::raw::live`), behind a dispatch of compute
    /// pipeline `p` (by `count`, if the title's goes by one): where it is one of the programs that gather
    /// the title's reflections over time, their samples are written over what it gathered.
    #[cold]
    fn raw_reflections(&mut self, list: &HostList, p: &HostPipeline, count: crate::rr::raw::Count<'_>) {
        use crate::rr::raw;
        let Some(layer) = p.stages.first().and_then(|s| raw::Layer::of(&s.shader.hash)) else { return };
        let frame = self.numbers_on_card(list, raw::FRAME);
        let exposures = (layer == raw::Layer::Scene).then(|| self.numbers_on_card(list, raw::EXPOSURES)).flatten();
        let camera = (layer == raw::Layer::Scene && raw::grain()).then(|| self.numbers_on_card(list, raw::CAMERA)).flatten();
        // (Memory the title placed is followed where a texture the host writes lies there.)
        let view = |place| self.rr_view(place).map(|view| crate::descriptor::host::placed_texture(&view).unwrap_or(view));
        raw::gathered(list, layer, &view, &raw::Numbers { frame, exposures, camera }, count);
        self.after_foreign(list);
    }

    /// Ahead of the dispatch that chooses which points of glass get a ray: two panes one behind the other get one
    /// direction (`crate::glasspanes`). What it reads is where the title's tables, bound by now, say.
    #[cold]
    pub(crate) fn one_picture_in_double_glass(&mut self, list: &HostList) {
        if crate::glasspanes::before(list, self.glass_layer()) {
            self.after_foreign(list);
        }
    }

    /// The view the title's compute tables have where the glass that was drawn is, followed to the texture made for it where the
    /// title placed one.
    pub(crate) fn glass_layer(&self) -> Option<View> {
        let view = self.rr_view(crate::glasspanes::LAYER)?;
        Some(crate::descriptor::host::placed_texture(&view).unwrap_or(view))
    }

    /// With ray tracing off, behind a dispatch of `p`: the passes that stand in for what its rays would have given, where
    /// it is one of the programs they follow (`crate::ambient`).
    #[cold]
    fn light_without_rays(&mut self, list: &HostList, p: &HostPipeline) {
        use crate::ambient::{self, Ran, Role};
        let Some(stage) = p.stages.first() else { return };
        let Some(role) = Role::of(&stage.shader.hash) else { return };
        let frame = (role == Role::Resolve).then(|| self.numbers_on_card(list, ambient::FRAME)).flatten();
        let constants = stage.translated().used.iter().find(|u| u.root == RootType::Constants).map(|u| usize::from(u.slot));
        let first = match constants.and_then(|slot| self.compute.get(slot)) {
            Some(Root::Constants(words)) => words.first().copied(),
            _ => None,
        };
        let views = |place| self.rr_view(place).map(|view| crate::descriptor::host::placed_texture(&view).unwrap_or(view));
        let places = (role == Role::Measured).then(|| self.written_on_card(list, ambient::MEASURED)).flatten();
        if ambient::after(list, role, &Ran { views: &views, frame, first, places }) {
            self.after_foreign(list);
        }
    }

    /// Where the card wrote what the program just run has in the buffer its compute tables have at `place`, in the copy
    /// that view's slot shows, which `list` holds: the buffer, the byte there and how many there are. None for no such view.
    fn written_on_card(&self, list: &HostList, place: (usize, u64)) -> Option<(ID3D12Resource, u64, u64)> {
        let view = self.rr_view(place).filter(|view| matches!(view, View::Unordered(..) | View::Placed(true, ..)))?;
        let (copy, address, len) = crate::descriptor::host::buffer_copy(&view)?;
        let (at, bytes) = (copy.offset_in(address)?, len.min(copy.left(address)));
        let copy = copy.shared();
        let buffer = copy.buffer.clone();
        list.hold(Box::new(copy));
        Some((buffer, at, bytes))
    }

    /// Where the card reads the first `len` bytes of the numbers the title's compute tables have at
    /// `place`, as the program just run with them did: constants ([`table_constants`]), or the start of a
    /// buffer it reads, in the copy that view's slot shows. The buffer, and the byte there (on 16). None
    /// for no such view.
    fn numbers_on_card(&mut self, list: &HostList, (place, len): ((usize, u64), u32)) -> Option<(ID3D12Resource, u64)> {
        let view = self.rr_view(place)?;
        let (address, size) = crate::rr::raw::shown(&view)?;
        if size < u64::from(len) || self.heaps[0] == 0 {
            return None;
        }
        if !matches!(view, View::Constant(..)) {
            // (Brought up to date for that program at its bind.)
            let (copy, ..) = crate::descriptor::host::buffer_copy(&view)?;
            let at = copy.offset_in(address).filter(|at| at.is_multiple_of(16))?;
            if copy.left(address) < u64::from(len) {
                return None;
            }
            let copy = copy.shared();
            let buffer = copy.buffer.clone();
            list.hold(Box::new(copy));
            return Some((buffer, at));
        }
        let host = crate::descriptor::heap(self.heaps[0] as This).host()?;
        // (Outside a bind: `HostList::card_constants_at`.)
        list.owe_card_copy_wait();
        match table_constants(list, host, &mut self.memo, &mut self.constants_once, address, len)? {
            Constants::At(buffer, offset) => Some((buffer, offset)),
            Constants::InHeap(_) => {
                let fed = crate::heapfeed::copy_holding(address, u64::from(len))?;
                Some((fed.buffer.clone(), fed.offset_in(address)?))
            }
        }
    }

    /// The view `dwords` dwords into the title's compute root table `slot`, for ray
    /// reconstruction's guides: only of a record that lies in a bound heap.
    fn rr_view(&self, (slot, dwords): (usize, u64)) -> Option<View> {
        let &Root::Table(base) = self.compute.get(slot)? else { return None };
        let heap = self.heap_of(base)?;
        let handle = crate::rr::hit::checked_handle(base, dwords, heap.start, heap.end())?;
        // Heaps of placed memory can have unreadable backing: probed before the record is read.
        if !crate::host::read_title(handle as *const u8, &mut [0; 16]) {
            return None;
        }
        crate::descriptor::view(handle)
    }

    /// The host pipeline of the bound pipeline for a draw: in play, one of depth-tested geometry not made yet is
    /// not waited for when the draw's depth target is at the render size (`crate::pipeline::host_pipeline_for_draw`,
    /// asked only then); a draw into a target of another size (a reflection probe, an impostor's tile, a
    /// portrait, drawn once) waits for it as before.
    fn draw_pipeline<'p>(&self) -> Option<&'p HostPipeline> {
        crate::pipeline::host_pipeline_for_draw(self.pipeline as This, || self.at_render_size())
    }

    /// Whether the draw is at the render size, its viewport over the whole target too: not a tile of an atlas at that
    /// size.
    fn at_render_size(&self) -> bool {
        #[cfg(test)]
        if let Some(at) = tests::TEST_AT_RENDER_SIZE.get() {
            return at;
        }
        let extent = crate::resource::texture_extent(self.depth as This);
        self.views_whole(extent) && crate::pipeline::at_render_extent(extent)
    }

    /// Whether the first viewport covers a target of size `extent` (`crate::pipeline::covers_target`).
    fn views_whole(&self, extent: u64) -> bool {
        self.viewports
            .first()
            .is_some_and(|v| crate::pipeline::covers_target(v.TopLeftX, v.TopLeftY, v.Width, v.Height, extent))
    }

    /// One draw in [`EXTENT_EVERY`] on this thread with its pipeline ready counts for the render size
    /// (`crate::pipeline::note_draw_extent`): a draw of depth-tested geometry into colour targets, its viewport
    /// over its whole depth target (not a depth-only pass, a shadow cascade's atlas, a tile).
    fn vote_render_extent(&self) {
        thread_local! {
            /// Draws seen on this thread (plain data: nothing to drop at the thread's end).
            static DRAWS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        if self.depth == 0 {
            return;
        }
        let n = DRAWS.with(|d| {
            let n = d.get();
            d.set(n.wrapping_add(1));
            n
        });
        if !n.is_multiple_of(EXTENT_EVERY) {
            return;
        }
        let extent = crate::resource::texture_extent(self.depth as This);
        if crate::pipeline::votes_for_render_size(
            crate::pipeline::draws_geometry(self.pipeline as This),
            self.views_whole(extent),
        ) {
            crate::pipeline::note_draw_extent(extent);
        }
    }

    /// Brings the host list up to date for a draw; false if the draw cannot
    /// run on the host.
    fn prepare(&mut self, list: &HostList, indexed: bool) -> bool {
        self.prepare_for(list, indexed, false)
    }

    /// As [`State::prepare`], for draws (`mesh` false) or mesh dispatches.
    fn prepare_for(&mut self, list: &HostList, indexed: bool, mesh: bool) -> bool {
        if crate::pipeline::is_skipped(self.pipeline as This) {
            return false;
        }
        let Some(p) = self.draw_pipeline() else {
            return false;
        };
        self.vote_render_extent();
        if p.compute || p.mesh != mesh {
            once!(mesh, "draw: a draw or mesh dispatch with another kind of pipeline is dropped");
            return false;
        }
        if p.rects && self.topology != RECTANGLES {
            // Its geometry stage would turn each triangle into a rectangle.
            once!("rectangle pipeline: drawn with another topology");
        }
        let p = self.quad_pipeline(p);
        // (No draw is recorded where it asks for a host list of its own: `crate::list` makes it again there. An indirect one
        // has brought its arguments up to date by then, and does so again in that list, before it.)
        if !self.alone.goes(p) {
            return false;
        }
        if !self.bind(list, p, false) {
            return false;
        }
        if !self.input_buffers(list, p.slots, indexed) {
            return false;
        }
        self.targets_used(list);
        #[cfg(feature = "diagnostics")]
        {
            use std::hash::{Hash, Hasher};
            let mut key = std::collections::hash_map::DefaultHasher::new();
            (&self.target_handles, self.depth_handle).hash(&mut key);
            crate::barriers::drawn(list, key.finish());
        }
        self.alone.prepared(p, self.ahead);
        true
    }

    /// The vertex buffers the pipeline's input layout reads (`slots`) and,
    /// for an indexed draw, the index buffer, on the host list, each brought
    /// up to date when the list is submitted. Recorded where the title set
    /// them anew or what a recording rests on moved ([`InputKey`]); a draw
    /// that finds both as recorded notes its use of the copies and records
    /// nothing. False if the index buffer has no host copy (the draw is
    /// dropped).
    fn input_buffers(&mut self, list: &HostList, slots: u32, indexed: bool) -> bool {
        let l = &list.list;
        // Before the finds: a change they do not see moves the count after.
        let at = (list.refresh_key(), crate::descriptor::stage::memory_seq(), crate::frame::current());
        let vertex_key = (at.0, at.1, at.2, slots);
        let index_key = (at.0, at.1, at.2, 0);
        let vertex_stands = self.input_vertex == Some(vertex_key);
        let index_stands = !indexed || self.input_index == Some(index_key);
        // What stands: its copies' use noted.
        for (index, shadow, address, len) in &self.input_copies {
            let (stands, who) = if *index { (indexed && index_stands, Who::Index) } else { (vertex_stands, Who::Vertex) };
            if stands {
                shadow.used_by(list, *address, *len, Ask::sized(who, *len));
            }
        }
        #[cfg(feature = "diagnostics")]
        INPUT_SETS[usize::from(vertex_stands && index_stands)].fetch_add(1, Ordering::Relaxed);
        if !vertex_stands {
            self.input_vertex = None;
            self.input_copies.retain(|c| c.0);
            // Whether every slot the layout reads got its host copy (one
            // without is asked again by the next draw).
            let mut whole = true;
            let mut views = [D3D12_VERTEX_BUFFER_VIEW::default(); 32];
            let mut count = 0;
            for (slot, (view, &v)) in views.iter_mut().zip(&self.vertex).enumerate() {
                if slots & 1 << slot == 0 {
                    continue;
                }
                count = slot + 1;
                if v.address == 0 || v.size == 0 {
                    continue;
                }
                let Some(shadow) = self.memo.find(v.address, u64::from(v.size), Asker::Vertex) else {
                    whole = false;
                    continue;
                };
                let mut size = v.size;
                if crate::viewguard::on() {
                    // A view longer than its buffer is invalid on the host.
                    size = crate::viewguard::backed_size(v.size, shadow.left(v.address));
                    if size == 0 {
                        once!("vertex buffer view: left unbound, its host copy has no bytes at the view's address");
                        crate::viewguard::acted(crate::viewguard::Acted::VertexUnbound);
                        // Asked again by the next draw.
                        whole = false;
                        continue;
                    }
                    if size < v.size {
                        once!("vertex buffer view: cut to the bytes its host copy has");
                        crate::viewguard::acted(crate::viewguard::Acted::VertexCut);
                    }
                }
                shadow.refresh(list, v.address, u64::from(size), Ask::sized(Who::Vertex, u64::from(size)));
                *view = D3D12_VERTEX_BUFFER_VIEW {
                    BufferLocation: shadow.gpu(v.address),
                    SizeInBytes: size,
                    StrideInBytes: v.stride,
                };
                self.input_copies.push((false, shadow.clone(), v.address, u64::from(size)));
            }
            // SAFETY: an open list; the views name live host buffers.
            unsafe {
                if count > 0 {
                    l.IASetVertexBuffers(0, Some(&views[..count]));
                }
            }
            if whole {
                self.input_vertex = Some(vertex_key);
            }
        }
        if !index_stands {
            self.input_index = None;
            self.input_copies.retain(|c| !c.0);
            let v = self.index;
            let Some(shadow) = self.memo.find(v.address, u64::from(v.size), Asker::Index) else {
                return false;
            };
            let mut size = v.size;
            if crate::viewguard::on() {
                // An indexed draw needs its index buffer: a copy with no
                // bytes at the view's address drops the draw.
                let Some(backed) = crate::viewguard::index_size(v.size, shadow.left(v.address)) else {
                    once!("index buffer view: draw dropped, its host copy has no bytes at the view's address");
                    crate::viewguard::acted(crate::viewguard::Acted::IndexDropped);
                    return false;
                };
                if backed < v.size {
                    once!("index buffer view: cut to the bytes its host copy has");
                    crate::viewguard::acted(crate::viewguard::Acted::IndexCut);
                }
                size = backed;
            }
            shadow.refresh(list, v.address, u64::from(size), Ask::sized(Who::Index, u64::from(size)));
            let view = D3D12_INDEX_BUFFER_VIEW {
                BufferLocation: shadow.gpu(v.address),
                SizeInBytes: size,
                Format: DXGI_FORMAT(v.format as i32),
            };
            // SAFETY: an open list; the view names a live host buffer.
            unsafe { l.IASetIndexBuffer(Some(&view)) };
            self.input_copies.push((true, shadow.clone(), v.address, u64::from(size)));
            self.input_index = Some(index_key);
        }
        true
    }

    /// The render targets and the depth texture noted as the draw uses
    /// them (`HostList::uses`: the title's barriers have them in the
    /// layouts it needs), unless the list's last uses are as the last note
    /// of these targets left them.
    fn targets_used(&mut self, list: &HostList) {
        #[cfg(feature = "diagnostics")]
        use crate::descriptor::host::drawstat;
        const RENDER_TARGET: u32 = 0x4;
        let depth_state = if self.depth == 0 { 0 } else { self.depth_state };
        if self.targets_noted == Some((list.uses_key(), depth_state)) {
            #[cfg(feature = "diagnostics")]
            {
                drawstat::add(drawstat::TARGETS_SKIPPED, 1);
                self.check_targets(list, RENDER_TARGET, depth_state);
            }
            return;
        }
        for &t in &self.targets {
            crate::list::uses(list, t as This, RENDER_TARGET);
        }
        if self.depth != 0 {
            crate::list::uses(list, self.depth as This, depth_state);
        }
        self.targets_noted = Some((list.uses_key(), depth_state));
        #[cfg(feature = "diagnostics")]
        drawstat::add(drawstat::TARGETS_NOTED, 1);
    }

    /// Diagnostics builds, at skipped notes: each target and the
    /// depth texture looked up in the list's last uses; one whose last use
    /// is another than the draw's counted, the first 16 said.
    #[cfg(feature = "diagnostics")]
    fn check_targets(&self, list: &HostList, target_state: u32, depth_state: u32) {
        use crate::descriptor::host::drawstat;
        let wanted = self
            .targets
            .iter()
            .map(|&t| (t, target_state))
            .chain((self.depth != 0).then_some((self.depth, depth_state)));
        for (t, state) in wanted {
            let Some(copy) = crate::resource::host_copy_made(t as This) else { continue };
            drawstat::add(drawstat::TARGETS_COMPARED, 1);
            let want = crate::host::use_class(crate::host::legal_for(copy.flags(), state));
            let found = list.last_use(&copy);
            if found == Some(want) {
                continue;
            }
            drawstat::add(drawstat::TARGETS_DIFFERENT, 1);
            static SAID: AtomicU64 = AtomicU64::new(0);
            if SAID.fetch_add(1, Ordering::Relaxed) < 16 {
                tracing::warn!(
                    texture = format_args!("{t:#x}"),
                    wanted = format_args!("{want:#x}"),
                    found = ?found,
                    key = ?list.uses_key(),
                    "bind path check: a draw skipped the note of its targets with a target last used otherwise (the \
                     first 16 are said)"
                );
            }
        }
    }

    /// A descriptor a shader reads through a table: its host slot made if
    /// it changed, constant data copied, textures made readable.
    /// What draws and dispatches share: heaps, our root signature, the
    /// pipeline, and per stage the user data, root views and the
    /// descriptors its tables hold.
    /// False if the draw or dispatch must not run: a root SRV it reads
    /// could not be given a view.
    pub(crate) fn bind(&mut self, list: &HostList, p: &HostPipeline, compute: bool) -> bool {
        let _zone = leonida_tracy::zone_fine!("draw: bind (pipeline, roots, tables)");
        let _work = crate::phasework::enter(crate::phasework::Kind::Bind);
        self.unbound_for_rays = false;
        // Where freed memory is held for the lists that may read it, the list is live from before any address is looked up
        // (`HostList::hold_copy` has the commands that bind nothing).
        if crate::pieces::holds_freed() {
            self.live.begin();
        }
        // The constants this bind copies on the card wait once for the shader
        // work recorded before it (`crate::barriers::card_copy_before`).
        list.owe_card_copy_wait();
        // A replacement's code may store where the title's does not: no depth
        // texture and twin are held equal through it (`crate::barriers::twins`).
        if list.list.twins_held() && p.stages.iter().any(|s| s.translated().replaced) {
            list.list.twins_let_go();
        }
        // Scope thread-local weak shadow lookups (`descriptor::host::find_in_list`)
        // to this list while binding this draw/dispatch (zero TLS traffic when off).
        let _memo = crate::descriptor::host::copy_memo()
            .then(|| crate::descriptor::host::memo_scope(std::ptr::from_ref(list) as usize));
        // The pass that gave a depth plane what shaders wrote to its twin
        // (`HostList::twin_out`) left the list with state of its own.
        if list.pass_state_left() {
            self.set_again(list);
        }
        if compute || crate::cardzones::draws_by_pipeline() {
            crate::cardzones::mark(list, p.pso.as_raw() as u64, || crate::cardzones::pipeline(p));
        } else {
            crate::cardzones::mark(list, self.targets_key | 2, || self.targets_name());
        }
        let l = &list.list;
        CAST_USE.with_borrow_mut(CastUse::clear);
        #[cfg(feature = "diagnostics")]
        self.watch_picks(p, compute);
        // Heaps first: a root signature with directly indexed heaps must be
        // set after them.
        if self.host_heaps != self.heaps {
            let mut heaps: [Option<ID3D12DescriptorHeap>; 2] = [None, None];
            let mut n = 0usize;
            for &h in &self.heaps {
                if h != 0
                    && let Some(host_heap) = crate::descriptor::heap(h as This).host()
                {
                    list.keep(&host_heap.heap);
                    if n < heaps.len() {
                        heaps[n] = Some(host_heap.heap.clone());
                        n += 1;
                    }
                }
            }
            // SAFETY: an open list and shader-visible heaps.
            unsafe { l.SetDescriptorHeaps(&heaps[..n]) };
            self.host_heaps = self.heaps;
            self.host_roots = [0; 2];
        }
        let root = p.root.as_raw() as usize;
        self.bind_root_if_changed(compute, root, || {
            let _work = crate::phasework::enter(crate::phasework::Kind::CardPipeline);
            // SAFETY: an open list and a live root signature.
            unsafe {
                if compute {
                    l.SetComputeRootSignature(&p.root);
                } else {
                    l.SetGraphicsRootSignature(&p.root);
                }
            }
        });
        // A program of the shadows whose chain goes raw runs its raw pipeline, made under the same
        // root signature (`crate::raw_shadows`).
        let mut raw = if compute && crate::raw_shadows::armed() {
            self.raw_chains.bind_pipeline(p)
        } else {
            crate::raw_shadows::Bound::default()
        };
        // So does one of the reflections' that go raw (`crate::rr::raw`).
        if compute && crate::rr::raw::armed() && raw.pso.is_none() {
            raw.pso = crate::rr::raw::program(p);
        }
        if !self.sets_for(list, p, raw.pso.as_ref().map(|made| &made.0), compute) {
            return false;
        }
        for stage in &p.stages {
            let t = stage.translated();
            let plan = &stage.plan;
            // Diagnostics, with the fed heap's check: what the stage's roots
            // and tables ask of the fed heap is this program's.
            #[cfg(feature = "diagnostics")]
            let _fed = crate::heapfeed::Binding::stage(stage.shader.stage, &stage.shader.hash);
            #[cfg(feature = "diagnostics")]
            if plan.memory || plan.structures {
                crate::bvh::walker_bound(&stage.shader.hash);
            }
            if stage.walks_listed {
                crate::rt::walks_bound(&stage.shader.hash);
            }
            // Structures it picks from the view heap: kept for the list, or the dispatch is
            // dropped before the host side is ready.
            if stage.heap_structures && !crate::rt::heap_structures(list, &stage.shader.hash) {
                self.unbound_for_rays = true;
                return false;
            }
            // A program that reads title memory by address and traces no host structure walks
            // the console's structures, which nothing builds: dropped where `rt::drop_unbuilt`
            // says (an AMD card), else run with them. (One whose rays all miss walks nothing.)
            if plan.memory && !plan.structures && !stage.rays_miss && !crate::rt::walks_unbuilt(&stage.shader.hash) {
                self.unbound_for_rays = true;
                return false;
            }
            STORES.set(t.stores);
            #[cfg(feature = "diagnostics")]
            crate::nullviews::begin();
            // A stage that reads a view descriptor through a table reads
            // its view tables through lists (`t<SLOT_TABLES>`).
            let mut made = std::mem::take(&mut self.scratch.made);
            made.clear();
            let list_view = if plan.lists {
                match self.table_lists(list, t, stage, compute, &mut made) {
                    Some(view) => Some(view),
                    None => {
                        made.clear();
                        made.push((0, u32::MAX));
                        None
                    }
                }
            } else {
                #[cfg(feature = "diagnostics")]
                if !plan.table_used.is_empty() {
                    crate::descriptor::host::drawstat::add(crate::descriptor::host::drawstat::LIST_NONE, 1);
                }
                self.sampler_tables(list, &plan.table_used, compute);
                None
            };
            #[cfg(feature = "diagnostics")]
            crate::nullviews::end(stage.shader.stage, &stage.shader.hash);
            STORES.set(true);
            if made.iter().any(|m| m.1 == u32::MAX) {
                once!(
                    "draw: dropped, its tables' lists could not be made (a table nothing described, no scratch memory or \
                     no free slot)"
                );
                return false;
            }
            // What the shader stores through root views and raw addresses is
            // copied back into title memory afterwards.
            let writes = t.stores;
            // Title memory by address: what the shader finds it by.
            let memory = if plan.memory {
                // A shader that stores only through its views declares no copy of title memory
                // by address written (every one was, each list: GBs a frame compared on the
                // CPU).
                let writes = writes && t.stores_by_address;
                let Some(ready) = self.memory_ready(list, compute, writes) else {
                    once!("draw: dropped, its shader reads title memory by address and no view heap holds its views");
                    return false;
                };
                Some(ready)
            } else {
                None
            };
            // The views its replacement binds beyond the translation's interface
            // (`crate::shader_replace::Promoted`), and the shifts of their raw ones.
            let promoted_shifts = match &stage.promoted {
                Some(promoted) => match self.promoted(list, promoted, &stage.plan.tables, compute) {
                    Some(shifts) => shifts,
                    None => return false,
                },
                None => 0,
            };
            if let Some((param, dwords)) = stage.user_data {
                let mut values = std::mem::take(&mut self.scratch.values);
                values.clear();
                values.resize(dwords as usize, 0);
                for u in &t.host.user_data {
                    if u.root == RootType::Other(leonida_shader::emit::USER_PROMOTED_SHIFTS) {
                        values[u.index as usize] = promoted_shifts;
                        continue;
                    }
                    if u.root == RootType::Other(leonida_shader::emit::USER_VIEW_BIAS) {
                        let roots = if compute { &self.compute } else { &self.graphics };
                        values[u.index as usize] = view_bias(roots, &self.upload_blocks, u.slot, |a| {
                            self.memo.find(a, 1, Asker::ViewBias).map(|s| bias_in(s, a))
                        });
                        continue;
                    }
                    if let RootType::Other(kind) = u.root {
                        values[u.index as usize] =
                            self.host_word(compute, kind, u.slot, u.dword, memory.as_ref());
                        continue;
                    }
                    let listed = (u.root == RootType::Table).then(|| made.iter().find(|m| m.0 == u.slot)).flatten();
                    values[u.index as usize] = match listed {
                        Some(&(_, offset)) => offset,
                        None => self.user_value(compute, u.slot, u.root, u.dword),
                    };
                }
                // A raw sun trace reads dword 0 for nothing else: whether it tests near foliage's
                // alpha (`crate::raw_shadows::sun_leaf_shadows`).
                if raw.leaf && !values.is_empty() {
                    values[0] = u32::from(crate::raw_shadows::sun_leaf_shadows());
                }
                // SAFETY: an open list; `values` covers the parameter.
                unsafe { self.sent.constants(list, compute, param, &values) };
                self.scratch.values = values;
            }
            self.scratch.made = made;
            // The instance arrays of the top levels bound to the structure views (`crate::rt`).
            let mut arrays = [None; leonida_shader::emit::sites::RTAS_VIEWS as usize];
            for (views, srv) in [(&stage.root_cbvs, false), (&stage.root_srvs, true)] {
                for &(slot, param) in views {
                    if srv && slot == leonida_shader::emit::SLOT_MEMORY {
                        // Ours: the directory of title memory by address.
                        if let Some(m) = &memory {
                            // SAFETY: an open list; the directory lives as
                            // long as the process and the list holds it.
                            unsafe { self.sent.set(list, compute, param, Arg::Srv, m.directory) };
                        }
                        continue;
                    }
                    if srv && leonida_shader::emit::sites::is_rtas_slot(slot) {
                        // Ours: the host top level of the structure view the shader's
                        // query traces (`crate::rt`).
                        let k = u32::from(slot - leonida_shader::emit::sites::SLOT_RTAS);
                        let title = plan.structure_user[k as usize]
                            .and_then(|(slot, dword)| self.structure_view_address(compute, slot, dword));
                        let Some((gpu, array)) = crate::rt::structure(list, title, &stage.shader.hash, k) else {
                            self.unbound_for_rays = true;
                            return false;
                        };
                        // (its instance array, from the same look-up, for `u<SLOT_INSTANCES + k>`)
                        arrays[k as usize] = Some(array);
                        // SAFETY: an open list; the structure lives while the list holds it.
                        unsafe { self.sent.set(list, compute, param, Arg::Srv, gpu) };
                        continue;
                    }
                    if srv && slot == leonida_shader::emit::SLOT_TABLES {
                        // Ours: the stage's table lists, a one-view table of
                        // the scratch chunk that holds them.
                        if let Some(handle) = list_view {
                            // SAFETY: an open list; the slot is in the bound
                            // view heap and the list holds the chunk.
                            unsafe { self.sent.set(list, compute, param, Arg::Table, handle.ptr) };
                        }
                        continue;
                    }
                    if srv && slot == leonida_shader::emit::SLOT_STRIDES {
                        // Ours, not the title's: the shader picks buffers
                        // from the view heap by an index it computes.
                        match self.heap_buffers(list) {
                            // SAFETY: an open list; the table lives as long
                            // as the heap the list holds.
                            Some(gpu) => unsafe { self.sent.set(list, compute, param, Arg::Srv, gpu) },
                            None => {
                                once!("view heap: a shader picks buffers from one that is not set");
                                // A root view left unset is undefined: zeros.
                                if crate::viewguard::on() && !self.bind_heap_table_zeros(list, param, compute) {
                                    return false;
                                }
                            }
                        }
                        continue;
                    }
                    if srv && slot == leonida_shader::emit::SLOT_SHIFTS {
                        // Ours, not the title's: the bytes each raw buffer
                        // view of the bound view heap begins before the
                        // title's view, which the shader adds to its offsets.
                        match self.view_shifts(list) {
                            // SAFETY: an open list; the list holds the table.
                            Some(gpu) => unsafe { self.sent.set(list, compute, param, Arg::Srv, gpu) },
                            None => {
                                once!("view heap: a shader reads buffers through one that is not set");
                                // A root view left unset is undefined: zeros.
                                if crate::viewguard::on() && !self.bind_heap_table_zeros(list, param, compute) {
                                    return false;
                                }
                            }
                        }
                        continue;
                    }
                    let Some(&Root::View(address, size)) = self.roots_ref(compute).get(usize::from(slot))
                    else {
                        once!(slot, "root view: a shader reads one the title did not set");
                        // A root view left unset is undefined: zeros (a
                        // constant buffer view too, with the guards on).
                        let kind = if srv { Arg::Srv } else { Arg::Cbv };
                        if srv || crate::viewguard::on() {
                            if !root_at(&mut self.sent, list, kind, None, param, compute) {
                                return false;
                            }
                            if !srv {
                                crate::viewguard::acted(crate::viewguard::Acted::UnsetCbv);
                            }
                        }
                        continue;
                    };
                    if srv {
                        #[cfg(feature = "diagnostics")]
                        crate::nullviews::clear();
                        // The shader adds the bytes a raw view begins early by.
                        let gpu = self.root_srv(list, address, size, plan.biased(slot));
                        if !root_at(&mut self.sent, list, Arg::Srv, gpu, param, compute) {
                            return false;
                        }
                        #[cfg(feature = "diagnostics")]
                        crate::nullviews::root_made(stage.shader.stage, &stage.shader.hash);
                        continue;
                    }
                    // A constant buffer view inside a block the list handed
                    // out: the block's bytes (on 256 bytes of it only).
                    let block = self
                        .upload_view(list, address)
                        .map(|(_, _, gpu, _)| gpu)
                        .filter(|gpu| gpu % 256 == 0);
                    let gpu = block.or_else(|| root_view(list, &mut self.memo, address, size));
                    if gpu.is_none() {
                        if !crate::viewguard::on() {
                            continue;
                        }
                        // No host copy of the address, or no scratch memory
                        // for its bytes: zeros, not what the slot last held.
                        once!(slot, "root view: a constant buffer view reads memory with no host copy, it reads zeros");
                        crate::viewguard::acted(crate::viewguard::Acted::UncopiedCbv);
                    }
                    if !root_at(&mut self.sent, list, Arg::Cbv, gpu, param, compute) {
                        return false;
                    }
                }
            }
            if !stage.table_lists.is_empty() || !stage.root_constants.is_empty() {
                let roots = std::mem::take(&mut self.scratch.roots);
                for &(param, gpu) in &roots {
                    // SAFETY: an open list; the list's scratch memory, memory it holds or ours.
                    unsafe { self.sent.set(list, compute, param, Arg::Cbv, gpu) };
                }
                self.scratch.roots = roots;
            }
            for &(slot, param) in &stage.root_uavs {
                if crate::rt::is_positions_slot(slot) {
                    // Ours: the positions' pool, or the instance array of the top level bound
                    // to structure view k (`crate::rt`; a replacement that declares positions).
                    let gpu = match crate::rt::instances_view(slot) {
                        Some(k) => arrays[k],
                        None => {
                            // The positions the structures were built from, with no
                            // structure view bound to note the read: ordered against
                            // other queues' ray-tracing writes all the same.
                            list.note_rt_read();
                            crate::rt::pool()
                        }
                    };
                    let Some(gpu) = gpu else {
                        once!(slot, "dispatch: dropped, its shader reads positions the host side does not have (or its structure view is not bound)");
                        self.unbound_for_rays = true;
                        return false;
                    };
                    // SAFETY: an open list; the pool lives as long as the process, the array
                    // while the list holds it.
                    unsafe { self.sent.set(list, compute, param, Arg::Uav, gpu) };
                    continue;
                }
                if slot == leonida_shader::emit::sites::SLOT_RT_COUNTS {
                    // Ours: comparison mode's counters (`crate::rt`).
                    let Some(gpu) = crate::rt::counters() else {
                        self.unbound_for_rays = true;
                        return false;
                    };
                    // SAFETY: an open list; the buffer lives as long as the process.
                    unsafe { self.sent.set(list, compute, param, Arg::Uav, gpu) };
                    continue;
                }
                if slot == leonida_shader::emit::SLOT_FAULTS {
                    // Ours: where shaders note the pages they found empty.
                    if let Some(m) = &memory {
                        // SAFETY: an open list; the buffer lives as long as
                        // the process and the list holds it.
                        unsafe { self.sent.set(list, compute, param, Arg::Uav, m.faults) };
                    }
                    continue;
                }
                let address = match self.roots_ref(compute).get(usize::from(slot)) {
                    Some(&Root::View(address, _)) => Some(address),
                    _ => {
                        once!(slot, "root view: a shader writes through one the title did not set");
                        None
                    }
                };
                #[cfg(feature = "diagnostics")]
                crate::nullviews::clear();
                if !self.root_uav(list, address, param, compute, writes) {
                    return false;
                }
                #[cfg(feature = "diagnostics")]
                crate::nullviews::root_made(stage.shader.stage, &stage.shader.hash);
            }
        }
        #[cfg(feature = "diagnostics")]
        if CAST_USE.with_borrow(|c| c.both) {
            crate::formatviews::both_ways(&p.name);
        }
        true
    }

    /// Binds the views a stage's replacement declares beyond the translation's interface
    /// (`plan`, `crate::shader_replace::Promoted`), each the view at its entry of the title's
    /// table set now: a constant view as a root CBV, on 256 bytes (as a title's root constant
    /// view, [`root_view`]); a buffer view's bytes as a root SRV, on 16 bytes below them (as a
    /// title's root SRV, [`State::root_srv_place`]); the table views at their places in a run of
    /// dynamic slots taken for this bind and held until the list's submission has run, each made
    /// from the title's record (a constant view read as a raw buffer: a raw view of where its
    /// constants lie, [`table_constants`]) and its memory made readable, or a view of nothing of
    /// the shape the program declares where the entry holds no view of that kind. A view or root
    /// view that cannot be resolved reads zeros. The dword of shifts of the raw ones (two bits
    /// each, the bytes over 4, at the fields `Promoted` gives them). None if the draw must be
    /// dropped: no view heap or no free run of slots for table views, nothing to bind for a root
    /// view. Adapted from a GPL-3.0 port (see docs/credits.md).
    ///
    /// `tables`: the stage's own reads of its tables, whose ends bound a constant view read
    /// through a root view, which has none ([`constend`]).
    fn promoted(
        &mut self,
        list: &HostList,
        plan: &crate::pipeline::host::PromotedPlan,
        tables: &[crate::pipeline::host::TablePlan],
        compute: bool,
    ) -> Option<u32> {
        let promoted = plan.promoted;
        // The end of the fixed reads of the constants at an entry of a table.
        let end = |table: u8, entry: u32| {
            let reads = &tables.iter().find(|t| t.slot == table)?.constant_reads;
            reads.iter().find(|r| r.0 / 8 == entry).map(|r| r.1)
        };
        let mut shifts = 0u32;
        for (v, &param) in promoted.cbvs.iter().zip(&plan.cbvs) {
            let gpu = self.view_constants(list, compute, v.table, v.entry, end(v.table, v.entry));
            if !root_at(&mut self.sent, list, Arg::Cbv, gpu, param, compute) {
                return None;
            }
        }
        for (v, &param) in promoted.srvs.iter().zip(&plan.srvs) {
            let range = match self.promoted_view(compute, v.table, v.entry) {
                Some(View::Constant(address, size)) => Some((address, u64::from(size))),
                Some(view) => crate::descriptor::host::buffer_range(&view),
                None => None,
            };
            // On 4 bytes, as a raw view's bytes are: the rest of 16 is the shift the shader adds.
            // The bytes the program reads and not the view's, which may be of a whole buffer: they
            // are copied whole at each submission ([`refresh_root_srv`]).
            let place = range
                .filter(|&(address, len)| address != 0 && len != 0 && address.is_multiple_of(4))
                .and_then(|(address, _)| self.root_srv_place(list, address, u64::from(v.bytes)));
            let gpu = place.map(|(gpu, offset)| {
                let bias = offset & 15;
                shifts |= ((bias as u32 >> 2) & 3) << (2 * u32::from(v.reg - crate::shader_replace::PROMOTED_BASE));
                gpu - bias
            });
            if !root_at(&mut self.sent, list, Arg::Srv, gpu, param, compute) {
                return None;
            }
        }
        let Some(param) = plan.table else {
            return Some(shifts);
        };
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        };
        let Some(host) = heap.and_then(|h| h.host()) else {
            once!("draw: dropped, its replacement binds table views without a bound view heap");
            return None;
        };
        let n = promoted.tables.len() as u32;
        let Some(first) = host.dynamic(n) else {
            once!(n, "draw: dropped, no free run of slots for its replacement's table views");
            return None;
        };
        self.dynamic.push((host.serial, first, n));
        for (at, t) in promoted.tables.iter().enumerate() {
            let index = first + at as u32;
            let view = self.promoted_view(compute, t.table, t.entry);
            let kind = if t.uav { ResourceType::Uav } else { ResourceType::Srv };
            match view {
                // A constant view read as a raw buffer: where its constants lie.
                Some(View::Constant(address, size)) if !t.uav && t.raw() && address != 0 && size != 0 => {
                    let at = match table_constants(list, host, &mut self.memo, &mut self.constants_once, address, size) {
                        Some(Constants::At(buffer, offset)) => Some((buffer, offset)),
                        Some(Constants::InHeap(units)) => {
                            crate::heapfeed::card_buffer().map(|(buffer, ..)| (buffer, u64::from(units) * 16))
                        }
                        None => None,
                    };
                    match at {
                        Some((buffer, offset)) => host.raw_at(index, &buffer, offset, u64::from(size)),
                        None => host.null_raw_at(index),
                    }
                }
                Some(view) if promoted_kind(&view, t.uav) => {
                    if let Some(resource) = host.make_held(index, &view) {
                        self.held.push(HeldResource(resource));
                    }
                    readable(list, kind, &view, None);
                }
                _ => host.null_shaped_at(index, t.uav, t.shape),
            }
            if let Some(field) = t.shift_field {
                shifts |= ((host.shift_of(index) >> 2) & 3) << (2 * u32::from(field));
            }
        }
        // SAFETY: an open list; the slots are in the bound view heap and held by the list.
        unsafe { self.sent.set(list, compute, param, Arg::Table, host.gpu_handle(first).ptr) };
        Some(shifts)
    }

    /// The host address, on 256 bytes, of the constants the view at entry `entry` of the title's
    /// table at root parameter `table` names, `end` where the program's fixed reads of them end:
    /// where the list holds them so, else as [`State::promoted_constants`] says. None for no view of
    /// constants.
    fn view_constants(&mut self, list: &HostList, compute: bool, table: u8, entry: u32, end: Option<u32>) -> Option<u64> {
        let Some(View::Constant(address, size)) = self.promoted_view(compute, table, entry) else { return None };
        if address == 0 || size == 0 {
            return None;
        }
        let gpu = match end.and_then(|end| self.ended_constants(list, address, size, end)) {
            Some((_, _, gpu, _)) => Some(gpu),
            None => self.upload_view(list, address).map(|(_, _, gpu, _)| gpu).filter(|gpu| gpu % 256 == 0),
        };
        gpu.or_else(|| self.promoted_constants(list, address, size, end))
    }

    /// The host address, on 256 bytes, of the `size` bytes of constants at title `address` for
    /// [`State::promoted`], `end` where the stage's fixed reads of them end: where the card holds
    /// them, or a copy in the list's scratch memory. The title keeps its constants on 16 bytes, not
    /// 256, so most are copied, and only what the program reads is ([`promoted_bytes`]): a title's
    /// root view has no size and takes 64 KiB, and as many for each of these copied some 10 MB a
    /// frame on the thread that submits. The copy is the one the translation makes of a table's
    /// constants: filled at the list's close where it can be (`crate::fillclose`), zeros behind it,
    /// and once a list for the same bytes ([`constonce::Places`]).
    fn promoted_constants(&mut self, list: &HostList, address: u64, size: u32, end: Option<u32>) -> Option<u64> {
        let len = match root_constants(list, &mut self.memo, address, u64::from(size), promoted_bytes(size, end))? {
            RootConstants::At(gpu) => return Some(gpu),
            // (64 KiB at most: it fits.)
            RootConstants::ToCopy(len) => len as u32,
        };
        let key = constonce::key_of(list);
        if let Some(((), gpu)) = self.constants_promoted.find_at(key, address, len) {
            return Some(gpu);
        }
        let (gpu, to) = list.scratch(u64::from(len))?;
        if constend::on() {
            // SAFETY: the room is the scratch memory's, in blocks of 256 bytes; the fill writes the
            // first `len` alone.
            unsafe { constend::zero_tail(to, len, None) };
        }
        list.defer_fill(to, address as *const u8, len as usize, crate::host::StepFrom::FillTable);
        rawviews::constants_filled();
        self.constants_promoted.note_at(key, address, len, &(), gpu);
        Some(gpu)
    }

    /// The view at entry `entry` of the title's table at root parameter `table` (of the compute
    /// or graphics roots), if one is set there and the entry lies in its heap.
    fn promoted_view(&self, compute: bool, table: u8, entry: u32) -> Option<View> {
        let Some(&Root::Table(handle)) = self.roots_ref(compute).get(usize::from(table)) else {
            return None;
        };
        let heap = self.heap_of(handle)?;
        if entry >= entries_in(heap, handle) {
            return None;
        }
        crate::descriptor::view(handle + u64::from(entry) * 32)
    }

    /// Binds a root UAV: a raw unordered access view of the title buffer's
    /// host copy from `address` on, as a one-view table (a null view
    /// without an address, without a host copy shaders can write, or at an
    /// address not on 16 bytes). With `writes`, what the shader stored is copied
    /// back into title memory when the list has run. False if the draw
    /// must be dropped.
    /// shortcut: a root view has no size: the view, the refresh and the
    /// copy back cover all that is left of the title's buffer.
    fn root_uav(&mut self, list: &HostList, address: Option<u64>, param: u32, compute: bool, writes: bool) -> bool {
        const UNORDERED: i32 = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0;
        let find = |a: u64| {
            // (The state keeps it: counted on itself.)
            let s = crate::descriptor::host::find_in_list(a, 1)?.shared();
            let flags = s.host_shape().1;
            if flags.0 & UNORDERED == 0 {
                once!("root UAV: of a buffer whose host copy shaders cannot write");
                return None;
            }
            Some(s)
        };
        let ready = |a: u64, s: &std::sync::Arc<crate::shadow::Shadow>| {
            let len = s.left(a);
            #[cfg(feature = "diagnostics")]
            crate::rootsize::used(true, a, 0, len, s.left(a));
            s.refresh(list, a, len, Ask::sizeless(Who::RootUav));
            if writes {
                crate::fedsame::declared(a, len);
                s.gpu_writes(list, a, len);
            }
        };
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        };
        let Some((heap, host)) = heap.and_then(|h| Some((h, h.host()?))) else {
            once!("draw: dropped, a root UAV without a bound view heap");
            return false;
        };
        let key = (std::ptr::from_ref(heap) as usize, address.unwrap_or(0), 0);
        let (index, shadow) = match self.root_uav_slots.get(&key) {
            Some((index, shadow)) => (*index, address.zip(shadow.clone())),
            None => {
                let shadow = address.and_then(|a| find(a).map(|s| (a, s)));
                let Some(index) = host.dynamic(1) else {
                    return false;
                };
                #[cfg(feature = "diagnostics")]
                crate::descriptor::host::drawstat::add(crate::descriptor::host::drawstat::SLOTS_ROOT_UAVS, 1);
                self.dynamic.push((host.serial, index, 1));
                if let Some((a, s)) = &shadow {
                    // SAFETY: a live buffer.
                    let base = unsafe { s.buffer.GetGPUVirtualAddress() };
                    let offset = s.gpu(*a) - base;
                    // Raw views start on 16 bytes: from the 16 bytes
                    // below, and the shader adds the rest to its offsets
                    // (`leonida_shader::emit::USER_VIEW_BIAS`).
                    let bias = offset & 15;
                    let len = s.left(*a);
                    host.raw_uav_at(index, &s.buffer, offset - bias, len + bias);
                }
                if shadow.is_none() {
                    host.null_raw_uav_at(index);
                    #[cfg(feature = "diagnostics")]
                    if let Some(a) = address {
                        use crate::descriptor::host::buffer_null as w;
                        crate::nullviews::path(crate::nullviews::PATH_ROOT);
                        crate::nullviews::made_null(if crate::shadow::find(a, 1).is_some() { w::NOT_WRITABLE } else { w::NO_COPY });
                    }
                }
                self.root_uav_slots
                    .insert(key, (index, shadow.as_ref().map(|(_, s)| s.clone())));
                (index, shadow)
            }
        };
        if let Some((a, s)) = &shadow {
            ready(*a, s);
        }
        let handle = host.gpu_handle(index);
        // SAFETY: an open list; the slot is in the bound view heap.
        unsafe { self.sent.set(list, compute, param, Arg::Table, handle.ptr) };
        true
    }

    /// The host address a root SRV at `address` is bound at
    /// ([`root_srv_at`]): of its bytes in a block the list handed out
    /// (`UploadBlock`: the block's bytes in this host list's upload memory,
    /// no copy of title memory, nothing to bring up to date), or in the
    /// title buffer's host copy, brought up to date and held by the list
    /// ([`refresh_root_srv`]); from the 16 bytes below for a shader that
    /// adds the rest (`leonida_shader::emit::USER_VIEW_BIAS`). None, for
    /// zeros: a null address, no host copy, or an address not on 16 bytes
    /// of a shader that adds nothing (its every read would be shifted).
    ///
    /// A root descriptor, not a view: the title binds a root SRV at every
    /// draw by its address alone, and a descriptor is that address in the
    /// host copy, with no slot taken and no view made for a bind. Nothing
    /// bounds the shader's reads; the copy reaches to its buffer's end.
    /// shortcut: a root view has no size; without the engine's
    /// (`crate::rootsize`) all that is left of its buffer is brought up to
    /// date. (Root views were taken as 1 MiB: 1,452 of the 2,021 mesh vertex
    /// streams of a cutscene frame reach further, and what lay past the
    /// first megabyte was never brought up to date - meshes without bodies,
    /// exploded triangles.)
    fn root_srv(&mut self, list: &HostList, address: u64, size: u64, biased: bool) -> Option<u64> {
        let (gpu, offset) = self.root_srv_place(list, address, size)?;
        match (biased, offset & 15) {
            (true, bias) => Some(gpu - bias),
            (false, 0) => Some(gpu),
            (false, _) => {
                once!(address = format_args!("{address:#x}"), "root SRV: not on 16 bytes, it reads zeros");
                #[cfg(feature = "diagnostics")]
                {
                    crate::nullviews::path(crate::nullviews::PATH_ROOT);
                    crate::nullviews::made_null(crate::descriptor::host::buffer_null::ROOT_OFF_16);
                }
                None
            }
        }
    }

    /// [`State::root_srv`]'s host place of the bytes at title `address`: their host GPU address
    /// and their offset in the buffer that holds them, made ready for `list` to read `size` of
    /// them. None without a host copy.
    fn root_srv_place(&mut self, list: &HostList, address: u64, size: u64) -> Option<(u64, u64)> {
        #[cfg(feature = "diagnostics")]
        let null = |why: u8| {
            crate::nullviews::path(crate::nullviews::PATH_ROOT);
            crate::nullviews::made_null(why);
        };
        #[cfg(feature = "diagnostics")]
        use crate::descriptor::host::buffer_null;
        if crate::shadow::in_null_page(address) {
            return None;
        }
        let (gpu, offset) = if self.in_upload_block(address) {
            let Some((_, offset, gpu, _)) = self.upload_view(list, address) else {
                #[cfg(feature = "diagnostics")]
                null(buffer_null::NO_COPY);
                return None;
            };
            (gpu, offset)
        } else {
            let Some(s) = self.memo.find(address, 1, Asker::RootSrv) else {
                #[cfg(feature = "diagnostics")]
                null(buffer_null::NO_COPY);
                return None;
            };
            let left = s.left(address);
            #[cfg(feature = "diagnostics")]
            crate::copystat::ROOT_WINDOW_REACH.note(s.window(), size, left);
            refresh_root_srv(list, s, address, size, left);
            // SAFETY: a live buffer.
            let base = unsafe { s.buffer.GetGPUVirtualAddress() };
            (s.gpu(address), s.gpu(address) - base)
        };
        Some((gpu, offset))
    }

    /// `LEONIDA_FAST_HEAP_TABLES=0` disables the early `(list.id(), heaps)` cache
    /// check in `heap_buffers` and `view_shifts` (default: on).
    #[inline]
    fn fast_heap_tables() -> bool {
        crate::perf_flags::fast_heap_tables()
    }

    /// For a shader that reads buffers through descriptors from tables or
    /// the view heap: the GPU address of the bound view heap's table of raw
    /// view shifts by host slot (`leonida_shader::emit::SLOT_SHIFTS`), held
    /// by `list`.
    fn view_shifts(&mut self, list: &HostList) -> Option<u64> {
        let id = list.id();
        if Self::fast_heap_tables()
            && self.heap_tables[1].0 == id
            && self.heap_tables[1].1 == self.heaps
            && self.heap_tables[1].2 != 0
        {
            return Some(self.heap_tables[1].2);
        }
        let heap = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())?;
        let host = heap.host()?;
        let gpu = host.shifts_gpu()?;
        let asked = (id, self.heaps, gpu);
        if self.heap_tables[1] == asked {
            return Some(gpu);
        }
        self.heap_tables[1] = asked;
        // The list may outlive the title's heap object, which owns the table.
        if let Some(buffer) = host.shifts_buffer()
            && list.first_use(buffer.as_raw() as usize)
        {
            list.keep(buffer);
        }
        Some(gpu)
    }

    /// Binds the buffer of zeros standing for a view heap's stride or shift
    /// table (`crate::shadow::heap_table_zeros`) as the root SRV at `param`,
    /// for a shader that reads buffers through a view heap when none is set:
    /// every slot reads no buffer. False if there is nothing to bind.
    fn bind_heap_table_zeros(&mut self, list: &HostList, param: u32, compute: bool) -> bool {
        let Some(gpu) = crate::shadow::heap_table_zeros() else {
            return false;
        };
        // SAFETY: an open list; the buffer of zeros lives as long as the process.
        unsafe { self.sent.set(list, compute, param, Arg::Srv, gpu) };
        crate::viewguard::acted(crate::viewguard::Acted::HeapTable);
        true
    }

    /// For a shader that picks buffers from the view heap by an index it
    /// computes (SM 6.6 dynamic resources): the GPU address of the heap's
    /// table of element strides, with every buffer view of the heap given
    /// its host slot and its memory brought up to date when `list` is
    /// submitted. Tables tell us which views a draw reads; nothing tells
    /// us which of the heap's a computed index names, so all of them are
    /// made ready, once per list.
    /// shortcut: the buffers are read, not written: what such a shader
    /// writes through a picked unordered access view stays in the host
    /// copy. A list refreshes them where it first runs such a shader;
    /// title writes recorded later in the same list are not seen.
    fn heap_buffers(&mut self, list: &HostList) -> Option<u64> {
        let _zone = leonida_tracy::zone_fine!("draw: heap buffer views pass");
        let _work = crate::phasework::enter(crate::phasework::Kind::HeapPass);
        let id = list.id();
        if Self::fast_heap_tables()
            && self.heap_tables[0].0 == id
            && self.heap_tables[0].1 == self.heaps
            && self.heap_tables[0].2 != 0
        {
            return Some(self.heap_tables[0].2);
        }
        let heap = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())?;
        let host = heap.host()?;
        let gpu = host.strides_gpu()?;
        let asked = (id, self.heaps, gpu);
        if self.heap_tables[0] == asked {
            return Some(gpu);
        }
        self.heap_tables[0] = asked;
        // The sweep is once per list, but every bound table must live until
        // execution, including a second heap bound after the first sweep.
        if let Some(buffer) = host.strides_buffer() {
            list.keep(buffer);
        }
        // One key per list, as textures have: no title resource is there.
        const ONCE: usize = usize::MAX - 0x5e;
        if !list.first_use(ONCE) {
            return Some(gpu);
        }
        // The pass itself once per frame: per list it ran up to 51 times a
        // frame over 81,000 views and 4,100 host copies, 18 s of every
        // frame.
        // shortcut: what the title writes into such buffers between lists
        // of one frame is seen a frame late.
        // Once per frame, but again for a list of a render phase that is
        // submitted before every one that took it: with phases recorded out
        // of the title's order the first list recorded is not the first
        // submitted. Admitted passes go one by one through refresh, so a
        // later frame cannot overtake an earlier frame's copies
        // (`crate::phaseorder`).
        let frame = crate::frame::current();
        let Some(pass) = crate::phaseorder::PASS.take(frame) else {
            return Some(gpu);
        };
        crate::phasestats::pass_taken();
        let started = std::time::Instant::now();
        // (Every recording thread that comes to the pass waits for this one.)
        let _raised = crate::viewpass::raised_here();
        // Diagnostics: the pass is a phase of its own (`crate::vmcalls`).
        let _phase = crate::vmcalls::enter(crate::vmcalls::Phase::HeapPass);
        // Per host heap: what each slot's buffer view reads, kept from pass
        // to pass ([`Picks`]; to look at all 83,000 slots takes 0.1 s at
        // best). A pass looks again at the slots something named since the
        // last one: the title wrote the slot (`HostHeap::buffer_changes`),
        // a release ended its view (`descriptor::ended_in`), or the host
        // copies of its memory changed (`descriptor::stage::changes_in`).
        // At a heap's first pass, and after more releases or changes than
        // their logs keep, it looks at all of them.
        let ahead = crate::viewahead::on();
        let mut parts = crate::viewahead::Parts::begin(started);
        let mut kept = picks_wanted();
        parts.waited();
        let picks = kept
            .get_or_insert_with(Default::default)
            .entry(std::ptr::from_ref(host) as usize)
            .or_default();
        // The counts before anything is resolved: what this pass finds
        // shows every change and release up to them, and a later one names
        // its slots at the next pass.
        let seq = crate::descriptor::stage::seq();
        let ended = crate::descriptor::ended_count();
        let changes = crate::descriptor::stage::memory_changes_in(picks.seq, seq);
        let entries = crate::descriptor::ended_in(picks.ended, ended);
        let mut slots = host.buffer_changes();
        if let Some(beside) = &mut picks.early.beside {
            beside.written.extend_from_slice(&slots);
        }
        let mut why = [0u64; 5];
        // A pass after the first that looks at everything: a log lost what
        // it was asked for (`crate::stallcost`).
        let history_lost = picks.passes > 0 && (changes.is_none() || entries.is_none());
        let all = match (picks.passes, changes, entries) {
            (1.., Some(changes), Some(entries)) => {
                why[0] = slots.len() as u64;
                let named = picks.name(&mut slots, entries, changes);
                (why[1], why[2]) = (named[0] as u64, named[1] as u64);
                false
            }
            _ => {
                slots.extend(host.buffer_slots());
                slots.extend(picks.slots.keys().copied());
                true
            }
        };
        // The slots looked at ahead of the pass (`crate::viewahead`).
        let late = slots.len();
        // (From the first pass, which looks at every slot: each range it
        // notes goes into the index too. A range index for this pass on its
        // own is also in a GPL-3.0 port, see docs/credits.md.)
        if picks.passes == 0 && (ahead || crate::perf_flags::view_pass_index()) {
            picks.early.watched = Some(Default::default());
        }
        if ahead {
            picks.take_over(&mut slots);
            picks.early.heap = std::ptr::from_ref(heap) as usize;
            HEAP_AHEAD.store(std::ptr::from_ref(host) as usize, Ordering::Relaxed);
        }
        slots.sort_unstable();
        slots.dedup();
        parts.named(late, slots.len());
        if all {
            why[3] = slots.len() as u64;
        }
        picks.seq = seq;
        picks.ended = ended;
        picks.passes += 1;
        // In a diagnostics build, the sweep: a share of the heap's buffer
        // slots at every pass, named or not, so that each is looked at once
        // in `SWEEP_PASSES` passes. It checks the events above: a slot it
        // finds changed that none of them named is counted and said
        // (`HEAP_SWEEP_FOUND`), and brought up to date as a named one is.
        // (One run: none found in 45 reports, 16,000 slots swept a frame.)
        // Without it a slot is looked at when an event names it, and at no
        // other time.
        #[cfg(feature = "diagnostics")]
        let named = slots.len();
        #[cfg(feature = "diagnostics")]
        if !all {
            let share = host.buffer_slot_count().div_ceil(SWEEP_PASSES);
            let swept = host.buffer_slots_from(picks.cursor, share);
            picks.cursor = match swept.last() {
                Some(&last) if swept.len() == share => last.saturating_add(1),
                _ => 0,
            };
            for slot in swept {
                if slots[..named].binary_search(&slot).is_err() {
                    slots.push(slot);
                }
            }
            why[4] = (slots.len() - named) as u64;
        }
        for (count, n) in HEAP_PASS_WHY.iter().zip(why) {
            count.fetch_add(n, Ordering::Relaxed);
        }
        // Whether the device was there before the pass: a view that removes
        // it is named below.
        static GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut alive = !GONE.load(Ordering::Relaxed) && crate::descriptor::host::device_removed().is_none();
        // `LEONIDA_OPT_HEAP_SPANS=0`: every slot taken and put back, and the
        // spans worked out anew, as before the cache.
        let cached_spans = crate::perf_flags::opt_heap_spans();
        // The looks on up to four threads (`crate::viewpass`): one by one,
        // 1,000 to 1,900 slots took 5 to 10 ms of a frame at the wheel, and
        // to look at all 83,000 takes 0.1 s. A look that writes nothing
        // leaves what the copies' asks do on the asking thread to this one,
        // below, in its place in the order, as the device's check is. One
        // that writes (makes the slot's view, a host copy or a window) is
        // made whole where it is with `LEONIDA_VIEW_PASS_WRITES`, as every
        // recording thread makes its draws' slots; without, below on this
        // thread. (The handles are taken here: the title's heap object
        // stays on this thread.)
        let records: Vec<(u32, Option<u64>)> = slots.iter().map(|&index| (index, heap.handle(index))).collect();
        let writes = crate::viewpass::writes();
        let holds = crate::slotfree::holds_buffers();
        let mut wrote = 0u64;
        let probe = |&(index, handle): &(u32, Option<u64>)| {
            let Some(handle) = handle else {
                return Some(Looked::Nothing);
            };
            let read = || {
                let view = host.made_view(index, handle)?;
                let copy = crate::descriptor::host::buffer_copy_unwritten(&view)?;
                Some(Looked::Read(view, copy, crate::descriptor::entry_at(handle)))
            };
            read().or_else(|| {
                // (A slot kept for the lists in flight is left as it is, below.)
                if !writes || (holds && crate::slotfree::waits(handle)) {
                    return None;
                }
                // Made for the pass: what is found here it keeps.
                Some(host.mirror_in_pass(index, handle).map_or(Looked::Nothing, |view| {
                    let (view, picked) = look_whole(view, handle);
                    Looked::Whole(view, picked)
                }))
            })
        };
        let (threads, share) = (crate::viewpass::threads(), crate::viewpass::share());
        // Looked at ahead, a look is short: the threads' making costs more
        // than it saves below some thousand slots each.
        let share = if ahead { share.saturating_mul(4) } else { share };
        // Beside the looks of a pass that is shared out, its asks of its list, of the spans as they are now: the looks
        // move few of them, and those are asked anew below as where the asks were made ahead (`crate::viewahead`).
        // Some 6,500 copies are asked for a frame, one after the other 1.3 to 1.9 ms. (Each is noted as read here: the
        // note `Shadow::refresh` begins with. The copies' watch is told of each ask by itself.)
        let beside = !ahead && cached_spans && crate::viewpass::asks_beside() && !crate::poolheap::watch::on();
        let asks = std::sync::Mutex::new(None);
        let looks = {
            let spans = &picks.spans;
            crate::viewpass::look(&records, threads, share, probe, || {
                if beside {
                    let of = spans.values().map(|span| {
                        span.shadow.place.asked(Who::HeapViews);
                        (&span.shadow, span.min_from, span.max_to)
                    });
                    *asks.lock().unwrap_or_else(|e| e.into_inner()) = crate::host::HeapAsks::of(of, || false);
                }
            })
        };
        if let Some(asks) = asks.into_inner().unwrap_or_else(|e| e.into_inner()) {
            picks.early.asks = Some(asks);
            picks.asks_stand();
        }
        // What changed is told to the pass's indexes behind the looks, all at once ([`books`]).
        let mut changes = Vec::new();
        looks.in_order(&records, |n, &(index, handle), looked| {
            // A slot the title freed and the lists in flight may read keeps what was found of it,
            // until it goes back to the pool and is named again (`crate::slotfree`).
            if holds && handle.is_some_and(crate::slotfree::waits) {
                return;
            }
            // For a slot of the sweep's share: whether the title wrote it
            // since the pass began, and the counts now. Taken before the
            // look, which may make a copy itself.
            #[cfg(feature = "diagnostics")]
            let swept = (n >= named)
                .then(|| (host.buffer_changed(index), crate::descriptor::stage::seq(), crate::descriptor::ended_count()));
            // Looked at by a thread of the pass with nothing written: its
            // view, the asks of its copy and the entry its record names; or
            // whole, the slot made: what it reads.
            let (view, looked, whole) = match looked {
                Some(Looked::Read(view, copy, entry)) => (Some(view), Some((copy, entry)), None),
                Some(Looked::Whole(view, picked)) => {
                    wrote += 1;
                    (Some(view), None, Some(picked))
                }
                Some(Looked::Nothing) => (None, None, None),
                None => (handle.and_then(|handle| host.mirror_in_pass(index, handle)), None, None),
            };
            let now = match (&view, handle) {
                (Some(view), Some(handle)) => {
                    // Every 64 views while the device lives (a cheap query).
                    if alive
                        && n % 64 == 63
                        && let Some(why) = crate::descriptor::host::device_removed()
                    {
                        alive = false;
                        GONE.store(true, Ordering::Relaxed);
                        let last: Vec<String> = slots[n - 63..=n]
                            .iter()
                            .filter_map(|&i| crate::descriptor::view(heap.handle(i)?).map(|v| format!("{i}: {v:?}")))
                            .map(|s| s.chars().take(200).collect())
                            .collect();
                        tracing::error!(why, slot = index, "host device: removed while buffer views of the heap were made; one of: {last:#?}");
                        crate::host::log_removal_context();
                    }
                    match looked {
                        _ if whole.is_some() => whole.flatten(),
                        // Looked at by a thread of the pass: what its asks
                        // do on this thread, here.
                        Some((copy, entry)) => copy.map(|copy| {
                            let watch = copy.watch;
                            let copy = copy.done().inspect(|(_shadow, _, _)| {
                                #[cfg(feature = "diagnostics")]
                                if host.shows(index, &_shadow.buffer) == Some(false) {
                                    HEAP_VIEWS_ELSEWHERE.fetch_add(1, Ordering::Relaxed);
                                }
                            });
                            Picked { copy, watch, entry }
                        }),
                        // The copy the slot shows (`buffer_copy`), not the
                        // one the view's range alone would find.
                        None => crate::descriptor::host::buffer_copy_watched(view).map(|(found, watch)| {
                            let copy = found.map(|((shadow, address, len), _)| {
                                #[cfg(feature = "diagnostics")]
                                if host.shows(index, &shadow.buffer) == Some(false) {
                                    HEAP_VIEWS_ELSEWHERE.fetch_add(1, Ordering::Relaxed);
                                }
                                (shadow.shared(), address, address + len)
                            });
                            Picked { copy, watch, entry: crate::descriptor::entry_at(handle) }
                        }),
                    }
                }
                _ => None,
            };
            #[cfg(feature = "diagnostics")]
            if let Some((written, seq_then, ended_then)) = swept
                && let before = picks.slots.get(&index)
                && let Some(what) = Picks::unheard(before, view.is_some(), now.as_ref())
                && !written
            {
                // Named since the pass began, for the next pass: by a
                // change of the copies of its memory, or by a release that
                // ended its view. (A log that lost some counts as naming.)
                let watches = [before.map(|p| p.watch), now.as_ref().map(|p| p.watch)];
                let changed = crate::descriptor::stage::changes_in(seq, seq_then).is_none_or(|told| {
                    let told = joined(told);
                    watches.iter().flatten().any(|watch| meets(&told, *watch))
                });
                let released = crate::descriptor::ended_in(ended, ended_then)
                    .is_none_or(|gone| before.and_then(|p| p.entry).is_some_and(|entry| gone.contains(&entry)));
                if !changed && !released {
                    HEAP_SWEEP_FOUND[what].fetch_add(1, Ordering::Relaxed);
                    static SAID: AtomicU64 = AtomicU64::new(0);
                    if SAID.fetch_add(1, Ordering::Relaxed) < 32 {
                        const WHAT: [&str; 5] = [
                            "its view had ended",
                            "its memory has no copy any more",
                            "its memory has a copy where it had none",
                            "its memory has another copy",
                            "its view reads another range of the same copy",
                        ];
                        let text: String =
                            view.as_ref().map(|v| format!("{v:?}")).unwrap_or_default().chars().take(200).collect();
                        tracing::warn!(
                            slot = index,
                            found = WHAT[what],
                            watched = ?before.map(|p| format!("{:#x}..{:#x}", p.watch.0, p.watch.1)),
                            entry = ?before.and_then(|p| p.entry),
                            view = %text,
                            "buffer views picked by index: the sweep found a slot changed that no event had named (the \
                             first 32 are said)"
                        );
                    }
                }
            }
            changes.extend(picks.note(index, now, cached_spans));
        });
        crate::viewpass::booked(changes.len(), || picks.tell(&changes));
        // (The copies nothing reads any more are let go here.)
        drop(changes);
        crate::viewpass::wrote(wrote);
        parts.looked();
        let expected = (ahead && crate::viewahead::checks()).then(|| {
            look_beside(heap, host, picks, &slots);
            expected_asks(picks)
        });
        // Per host copy, the span its picked views cover ([`Picks`]' own).
        let views = picks.views;
        let copies = picks.spans.len();
        // Made ahead or beside the looks, the asks go to the list as they
        // are, but for the copies whose span moved since: those are asked as
        // they are now.
        let (made, spans) = match picks.early.asks.take() {
            Some(asks) => {
                let (left, now) = picks.asks_taken();
                (Some((asks, left)), now.into())
            }
            None => (None, picks.published_spans_with(cached_spans)),
        };
        let watched = crate::poolheap::watch::on();
        if watched {
            crate::poolheap::watch::by_index(picks.spans.values().map(|span| span.shadow.span().0 as usize));
        }
        // Refresh can defer work on the list. Let heap destruction acquire
        // HEAP_PICKS independently of that work.
        drop(kept);
        crate::poolheap::watch::quiet(watched);
        if let Some((asks, left)) = made {
            list.take_heap_asks(asks, &left);
        }
        // Memory that is not write-watched is copied whole by every refresh
        // (and must be refreshed every frame so streamed geometry is never
        // drawn from stale buffers). Each copy tracks its own monotonic
        // last-refreshed frame stamp (`Shadow::whole_due`) so an unwatched
        // copy is refreshed at most once per strictly newer frame without
        // keeping a map of past copy IDs.
        for (shadow, from, to) in spans.iter() {
            if pass.leaves_out(shadow.unwatched(), || shadow.whole_due(frame)) {
                continue;
            }
            shadow.refresh(list, *from, to - from, Ask::sized(Who::HeapViews, to - from));
        }
        crate::poolheap::watch::quiet(false);
        parts.asked(copies);
        if let Some(expected) = expected {
            crate::viewahead::compare(&expected, &list.asked());
        }
        drop(pass);
        if ahead {
            crate::viewahead::passed();
        }
        HEAP_PASS_VIEWS[0].fetch_add(slots.len() as u64, Ordering::Relaxed);
        HEAP_PASS_VIEWS[1].fetch_add(copies as u64, Ordering::Relaxed);
        HEAP_BUFFER_PASSES.fetch_add(1, Ordering::Relaxed);
        HEAP_BUFFER_MICROS.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        // Whole passes against passes over named slots, for the A/B of
        // `LEONIDA_STREAM_HISTORY` (`crate::stallcost`).
        let kind = if all { crate::stallcost::Kind::WholePass } else { crate::stallcost::Kind::NamedPass };
        crate::stallcost::add(kind, started.elapsed());
        if history_lost {
            crate::stallcost::count(crate::stallcost::Count::HistoryLost);
        }
        static LOGGED: AtomicU64 = AtomicU64::new(0);
        // The first pass and every growth of the set by half.
        let seen = LOGGED.load(Ordering::Relaxed);
        if u64::from(views) > seen + seen / 2 {
            LOGGED.store(u64::from(views), Ordering::Relaxed);
            tracing::debug!(
                slots = slots.len(),
                views,
                copies,
                mb = spans.iter().map(|s| s.2 - s.1).sum::<u64>() >> 20,
                ms = started.elapsed().as_millis(),
                "buffer views picked by index: those of the heap made ready"
            );
        }
        Some(gpu)
    }

    /// For the frame listing, after a dropped dispatch's line: its group
    /// counts and the compute root arguments it was recorded with (root
    /// constants as hex dwords, root views with the title buffer they
    /// point into). A program that does not translate has no bindings to
    /// list; these say which memory it would have read and written.
    #[cfg(feature = "diagnostics")]
    fn list_dropped_roots(&self, groups: [u32; 3]) {
        crate::capture::op(0, || {
            use std::fmt::Write;
            let [x, y, z] = groups;
            let mut text = format!("  its roots ({x}x{y}x{z}):");
            for (slot, root) in self.compute.iter().enumerate() {
                match root {
                    Root::None => {}
                    Root::Table(a) => {
                        let _ = write!(text, " {slot}=table {a:#x}");
                    }
                    Root::Constants(v) => {
                        let _ = write!(text, " {slot}=constants {:x?}", &v[..v.len().min(48)]);
                    }
                    Root::View(a, size) => {
                        let _ = write!(text, " {slot}=view {a:#x}");
                        if *size != 0 {
                            let _ = write!(text, " of {size} bytes");
                        }
                        match crate::shadow::extent(*a) {
                            Some((start, len)) => {
                                let _ = write!(text, " in buffer {start:#x}+{len:#x}");
                            }
                            None => text.push_str(" in no buffer"),
                        }
                    }
                }
            }
            text
        });
    }

    /// Diagnostics: a draw, dispatch or indirect execution was recorded
    /// into `list` (`compute`: with the compute roots). Its unordered access
    /// views ([`State::view_keys`]) are compared with those bound earlier in
    /// the host list (`crate::barriers` counts):
    /// - `indirect`, an indirect execution of the title's record: `None`
    ///   when clamped, else the record's range. As
    ///   [`crate::barriers::Execution`] has it: the record in a view bound
    ///   earlier in the list, and
    ///   whether a title barrier ordering execute-indirect stands after the
    ///   last such bind; or bound nowhere earlier in it.
    /// - Whether a command that may store bound one of the views earlier in
    ///   the list with no barrier call since: on the host nothing orders the
    ///   two (texture transitions the layer records at binds are not
    ///   counted as barrier calls: an upper bound).
    #[cfg(feature = "diagnostics")]
    fn note_views(&mut self, list: &HostList, compute: bool, indirect: Option<Option<(u64, u64)>>) {
        let (calls, ordering) = crate::barriers::epochs(list);
        let id = list.id();
        let mut views = std::mem::take(&mut self.views);
        if views.list != id {
            views.bound.clear();
            views.indirect = false;
            views.list = id;
        }
        views.keys.clear();
        let stores = self.view_keys(compute, &mut views.keys);
        if let Some(record) = indirect {
            use crate::barriers::Execution;
            let first = !std::mem::replace(&mut views.indirect, true);
            let e = match record {
                None => Execution::Clamped,
                Some((at, len)) => {
                    let r = ViewKey::Range(at, at.saturating_add(len.max(1)));
                    match views.bound.iter().filter(|b| b.key.meets(&r)).map(|b| b.ordering).max() {
                        Some(last) => Execution::Bound(last < ordering),
                        None => Execution::Elsewhere,
                    }
                }
            };
            crate::barriers::execution(e, first);
        }
        if views.keys.iter().any(|k| views.bound.iter().any(|b| b.stored == Some(calls) && b.key.meets(k))) {
            crate::barriers::unordered(indirect.is_some());
        }
        let Views { bound, keys, .. } = &mut views;
        for k in keys.iter() {
            match bound.iter_mut().find(|b| b.key == *k) {
                Some(b) => {
                    b.ordering = ordering;
                    if stores {
                        b.stored = Some(calls);
                    }
                }
                None => bound.push(Bound { key: *k, ordering, stored: stores.then_some(calls) }),
            }
        }
        self.views = views;
    }

    /// Diagnostics: the unordered access views the bound pipeline's stages
    /// name, into `keys`: root views by the title's address and the size
    /// its setter stored (4 bytes when none), the first view of each table
    /// entry the program reads as unordered access (buffers by the range
    /// they view, textures by resource); the layer's own slots and the views
    /// a program picks from the heap by index are not seen. Whether a stage
    /// may store.
    #[cfg(feature = "diagnostics")]
    fn view_keys(&self, compute: bool, keys: &mut Vec<ViewKey>) -> bool {
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return false;
        };
        let roots = self.roots_ref(compute);
        let mut stores = false;
        for stage in &p.stages {
            let t = stage.translated();
            stores |= t.stores || t.stores_images;
            for &(slot, _) in &stage.root_uavs {
                if slot >= leonida_shader::emit::sites::SLOT_RTAS {
                    continue;
                }
                if let Some(&Root::View(address, size)) = roots.get(usize::from(slot)) {
                    keys.push(ViewKey::Range(address, address.saturating_add(size.max(4))));
                }
            }
            for u in t.used.iter().filter(|u| u.root == RootType::Table && u.kind == ResourceType::Uav) {
                let Some(&Root::Table(table)) = roots.get(usize::from(u.slot)) else {
                    continue;
                };
                let Some(view) = crate::descriptor::view(table + u64::from(u.table_offset_dwords) * 4) else {
                    continue;
                };
                let key = match (crate::descriptor::host::buffer_range(&view), &view) {
                    (Some((at, len)), _) => ViewKey::Range(at, at.saturating_add(len.max(1))),
                    (None, View::Unordered(r, _, desc)) => match crate::resource::buffer_bytes(*r as This) {
                        Some((base, size)) if desc.is_none() => {
                            ViewKey::Range(base as u64, (base as u64).saturating_add(size.max(1)))
                        }
                        _ => ViewKey::Texture(*r),
                    },
                    (None, View::Placed(true, _, desc)) => {
                        ViewKey::Texture((u64::from(desc[10]) | u64::from(desc[11]) << 32) as usize)
                    }
                    _ => continue,
                };
                keys.push(key);
            }
        }
        stores
    }

    /// A dispatch is left out because [`State::bind`] could not bind what it reads: what it writes stays old memory
    /// (`crate::unwritten`). Not one of the rays without a structure: on some cards those are left out for a whole run
    /// (`crate::rt::walks_unbuilt`), and the calls would be bounded, and slow, all along.
    #[cold]
    fn note_unbound(&self) {
        if !self.unbound_for_rays {
            crate::pipeline::note_unwritten(self.pipeline as This);
        }
    }

    /// Runs a dispatch on the host. `threads`: x, y and z count threads
    /// (`DispatchX` with the hardware's `USE_THREAD_DIMENSIONS`), else
    /// thread groups.
    pub(crate) fn dispatch(&mut self, list: &HostList, x: u32, y: u32, z: u32, threads: bool) {
        self.far_windows_wait = 0;
        if crate::pipeline::is_skipped(self.pipeline as This) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            crate::pipeline::note_unwritten(self.pipeline as This);
            #[cfg(feature = "diagnostics")]
            crate::pipeline::note_drop(self.pipeline as This);
            return;
        }
        // The console's structure builder never runs (`crate::bvh`): reached only with its
        // calls not hooked.
        if crate::pipeline::is_builder(self.pipeline as This) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            once!("ray-tracing structure builder: a stage of the console's is dispatched (its calls are not hooked), not run");
            #[cfg(feature = "diagnostics")]
            crate::pipeline::note_why_of(
                self.pipeline as This,
                "a stage of the console's ray-tracing structure builder, which never runs".to_owned(),
            );
            return;
        }
        let Some(p) = host_or_listed(self.pipeline as This) else {
            once!(
                pipeline = format_args!("{:#x}", self.pipeline),
                "dispatch: dropped, no host pipeline"
            );
            DROPPED.fetch_add(1, Ordering::Relaxed);
            crate::pipeline::note_unwritten(self.pipeline as This);
            #[cfg(feature = "diagnostics")]
            {
                crate::pipeline::note_drop(self.pipeline as This);
                self.list_dropped_roots([x, y, z]);
            }
            return;
        };
        if !p.compute {
            once!("dispatch: dropped, with a graphics pipeline");
            return;
        }
        if let Some(views_at) = p.hair_views {
            self.note_hair_tables(views_at);
        }
        // A helper pass of a shadow chain that goes raw (`crate::raw_shadows`): left out.
        if crate::raw_shadows::armed() && self.raw_chains.skip_pipeline(p) {
            return;
        }
        if self.fills_a_lamps_map(p) {
            return;
        }
        if p.glass_rays {
            self.one_picture_in_double_glass(list);
        }
        // Begin first-use coverage before `bind` resolves the compute
        // views; a failed bind still ends the command as dropped.
        #[cfg(feature = "diagnostics")]
        list.first_use_begin();
        if !self.bind(list, p, true) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            self.note_unbound();
            #[cfg(feature = "diagnostics")]
            list.first_use_end(false);
            return;
        }
        // One relaxed load without `LEONIDA_RR_HIT_DISTANCE` and ray reconstruction. (Raw reflections
        // leave the distances themselves, behind the dispatch.)
        if crate::rr::hit::armed() && !crate::rr::raw::live() {
            self.observe_rr_hit(list, p);
        }
        if crate::rr::water::armed() {
            self.observe_rr_water(list, p);
        }
        let asked = [x, y, z];
        let given = if threads { groups_of(p, asked) } else { asked };
        let [x, y, z] = if p.capped { crate::indirect::cap_direct(given) } else { given };
        if [x, y, z] != given {
            once!(?given, run = ?[x, y, z], "dispatch: the screen's particles ask for more groups than one dispatch runs, cut");
        }
        let [x, y, z] = if p.folds && y > crate::indirect::PART { fold([x, y, z]) } else { [x, y, z] };
        #[cfg(feature = "diagnostics")]
        if threads {
            let all = |n: [u32; 3]| n.iter().map(|n| u64::from(*n)).product();
            crate::list::note_dispatch_x(all(asked), all([x, y, z]));
        }
        if let Some(step) = p.exposure {
            crate::barriers::exposure::before(list, step);
        }
        #[cfg(feature = "diagnostics")]
        list.note_op(|| self.op_text(format!("dispatch {x}x{y}x{z}"), true));
        #[cfg(not(feature = "diagnostics"))]
        list.note_program(|| self.program_text("dispatch"));
        #[cfg(feature = "diagnostics")]
        let recorded = self.record_before(list, true, || format!("dispatch {x}x{y}x{z}"));
        let card = crate::phasework::enter(crate::phasework::Kind::CardDraw);
        // The copies into depth textures' twins the list owes: those this dispatch cannot reach wait on.
        let aside = list.list.owes_twins() && self.twins_aside(list, p, [x, y, z]);
        let (equal, held) = (list.list.twins_equal(), list.list.twins_held());
        match group_base(p) {
            Some((param, dword)) if x > crate::indirect::PART => {
                // More than the host runs in one dimension: in parts.
                // SAFETY: an open list with everything set; the parameter
                // and dword are the pipeline's.
                unsafe {
                    let mut base = 0;
                    while base < x {
                        list.list.SetComputeRoot32BitConstant(param, base, dword);
                        list.list.Dispatch((x - base).min(crate::indirect::PART), y, z);
                        base += crate::indirect::PART;
                    }
                    list.list.SetComputeRoot32BitConstant(param, 0, dword);
                }
                self.sent.forget(true, param);
            }
            // SAFETY: an open list with everything set.
            _ => unsafe { list.list.Dispatch(x, y, z) },
        }
        list.list.twins_back(aside);
        // A program that stores to no image writes no depth texture's twin
        // (`crate::barriers::twins`).
        if equal && p.stages.first().is_some_and(|s| !s.translated().replaced && !s.translated().stores_images) {
            list.list.twins_kept();
        }
        // Nor does any program of the title's write a depth texture its barriers
        // left for reads, or that one's twin.
        if held {
            list.list.twins_held_on();
        }
        drop(card);
        #[cfg(feature = "diagnostics")]
        crate::passrec::after(list, recorded);
        #[cfg(feature = "diagnostics")]
        list.first_use_end(x != 0 && y != 0 && z != 0);
        #[cfg(feature = "diagnostics")]
        self.note_views(list, true, None);
        crate::counts::add(crate::counts::Of::Dispatched);
        if crate::rr::raw::live() {
            self.raw_reflections(list, p, None);
        }
        if crate::ambient::armed() {
            self.light_without_rays(list, p);
        }
    }

    /// Ahead of a direct dispatch of `groups` thread groups of `p`, its tables bound, with copies into depth
    /// textures' twins owed on `list`: those it may need are recorded, under the layer's name for the card's times.
    /// Whether others wait on behind it (`crate::barriers::Recorder::twins_aside`).
    #[cold]
    fn twins_aside(&self, list: &HostList, p: &HostPipeline, groups: [u32; 3]) -> bool {
        crate::cardzones::own(list, "layer: depth textures and their twins");
        if !self.twins_wait_on(list, p, groups) {
            list.list.give_twins();
        }
        crate::cardzones::mark(list, p.pso.as_raw() as u64, || crate::cardzones::pipeline(p));
        list.list.twins_aside()
    }

    /// Whether what `p` reaches of the twins is known, and the copies it may need are recorded
    /// (`crate::barriers::duetwins::ahead_of_dispatch`).
    fn twins_wait_on(&self, list: &HostList, p: &HostPipeline, groups: [u32; 3]) -> bool {
        let [stage] = p.stages.as_slice() else { return false };
        if stage.translated().replaced {
            return false;
        }
        crate::barriers::duetwins::ahead_of_dispatch(list, &stage.shader.hash, groups, |slot, entry| {
            let Some(&Root::Table(table)) = self.roots_ref(true).get(usize::from(slot)) else { return None };
            match crate::descriptor::view(table + u64::from(entry) * 32)? {
                crate::descriptor::View::Unordered(resource, _, desc) => {
                    let texture = crate::resource::buffer_bytes(resource as This).is_none();
                    Some((texture.then(|| crate::resource::twin(resource as This)).flatten(), desc))
                }
                _ => None,
            }
        })
    }

    /// With the pass recorder on (`crate::passrec`), before an execution of
    /// the bound pipeline (`what`: the command as recorded): what it reads
    /// is recorded, and what [`crate::passrec::after`] copies of what it
    /// writes.
    #[cfg(feature = "diagnostics")]
    fn record_before(&self, list: &HostList, compute: bool, what: impl FnOnce() -> String) -> Option<crate::passrec::Token> {
        if !crate::passrec::on() {
            return None;
        }
        let p = crate::pipeline::host_pipeline(self.pipeline as This)?;
        let (targets, depth): (&[usize], _) =
            if compute { (&[], None) } else { (&self.targets, Some((self.depth, self.depth_state != DEPTH_READ))) };
        crate::passrec::before(list, p, what, || self.record_views(p, compute), targets, depth)
    }

    /// The views the tables of `p`'s stages name, as the title's records
    /// have them now: each table's entries the stage names and those it
    /// picks by a root constant (a range of several views is named by its
    /// first; a view the program reaches by a heap index it computes is not
    /// here).
    #[cfg(feature = "diagnostics")]
    fn record_views(&self, p: &HostPipeline, compute: bool) -> Vec<crate::passrec::Named> {
        let roots = self.roots_ref(compute);
        let mut out = Vec::new();
        for stage in &p.stages {
            for table_plan in &stage.plan.tables {
                let Some(&Root::Table(table)) = roots.get(usize::from(table_plan.slot)) else {
                    continue;
                };
                let mut entries: Vec<u32> = table_plan
                    .named
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.is_some())
                    .map(|(k, _)| k as u32)
                    .collect();
                for index in &table_plan.indexed {
                    let constant = self.user_value(compute, index.constant_slot, RootType::Constants, index.constant_dword);
                    entries.push(index.byte_offset.wrapping_add(constant << index.shift) / 32);
                }
                entries.sort_unstable();
                entries.dedup();
                for k in entries.into_iter().filter(|&k| k < LIST_MOST) {
                    if let Some(view) = crate::descriptor::view(table + u64::from(k) * 32) {
                        out.push(crate::passrec::Named { stage: stage.shader.stage, slot: table_plan.slot, entry: k, view });
                    }
                }
            }
        }
        out
    }

    /// Before a draw in a frame whose targets are dumped: the grid of
    /// pixels of its first target (`capture::probe_cells`), read now or as
    /// the draw before it on this list left it. With the draw's line in the
    /// frame's operations, for [`State::cells_after`].
    #[cfg(feature = "diagnostics")]
    fn cells_before(&self, list: &HostList) -> Option<(u64, usize, u64)> {
        let target = *self.targets.first()?;
        let texture = crate::resource::host_made(target as This)?;
        let (on, of, slot) = CELLS_READ.with(std::cell::Cell::get);
        let before = if on == std::ptr::from_ref(list) as usize && of == target {
            slot
        } else {
            crate::capture::probe_cells(&list.list, texture)?
        };
        Some((crate::capture::last_op(), target, before))
    }

    /// After the draw [`State::cells_before`] was called for: reads the
    /// grid again and notes the two for the frame's `frame-<n>-cells.txt`.
    #[cfg(feature = "diagnostics")]
    fn cells_after(&self, list: &HostList, before: Option<(u64, usize, u64)>) {
        CELLS_READ.with(|c| c.set((0, 0, 0)));
        let Some((op, target, before)) = before else { return };
        let Some(texture) = crate::resource::host_made(target as This) else { return };
        let Some(after) = crate::capture::probe_cells(&list.list, texture) else { return };
        crate::capture::cells_of_draw(op, target, before, after);
        CELLS_READ.with(|c| c.set((std::ptr::from_ref(list) as usize, target, after)));
    }

    /// With `LEONIDA_DUMP_DRAW_BYTES`, in a frame whose targets are dumped,
    /// after the draw's line in the frame's operations and before the draw:
    /// for each stage whose hash the switch names, the views its program
    /// reads, with where the host holds each one's bytes, to
    /// `capture::draw_bytes` (`frame-<n>-bytes.txt`).
    ///
    /// `arguments`: an indirect execution's record, read with the first
    /// named stage. Of a dispatch only that is read.
    #[cfg(feature = "diagnostics")]
    fn draw_bytes(&self, list: &HostList, arguments: Option<crate::capture::ByteView>) {
        let Some(wanted) = crate::capture::bytes_wanted() else { return };
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else { return };
        let mut arguments = arguments;
        // (The draw's line: the dump's own wait adds one.)
        let op = crate::capture::last_op();
        for stage in &p.stages {
            let hash = stage.shader.hash.to_ascii_lowercase();
            let mut entries = wanted.iter().filter(|w| hash.starts_with(w.hash.as_str())).peekable();
            if entries.peek().is_none() {
                continue;
            }
            let follows: Vec<&crate::capture::Follow> = entries.flat_map(|w| &w.follows).collect();
            let (notes, mut views) = if p.compute {
                (vec!["a dispatch: only its arguments are read".to_owned()], Vec::new())
            } else {
                self.bytes_of(stage, &follows)
            };
            if let Some(arguments) = arguments.take() {
                views.insert(0, arguments);
            }
            crate::capture::draw_bytes(list, op, stage.shader.hash.clone(), notes, views);
        }
    }

    /// [`State::draw_bytes`] for one stage of a draw: lines for what is not
    /// read, and the views to read (each with its name in the op record,
    /// its title address, and the host buffer and offset holding its bytes
    /// as the bind found them, or why none is read). Then, per follow, the
    /// source's word and the target's bytes at the offset it gives, or the
    /// bytes of the view its heap pick names.
    #[cfg(feature = "diagnostics")]
    fn bytes_of(
        &self,
        stage: &crate::pipeline::host::Stage,
        follows: &[&crate::capture::Follow],
    ) -> (Vec<String>, Vec<crate::capture::ByteView>) {
        use crate::capture::ByteView;
        // The host buffer, the offset in it, what it is, and the bytes of
        // it from there that hold the view's memory; or why none is read.
        type Host = Result<(ID3D12Resource, u64, String, u64), String>;
        let t = stage.translated();
        let mut notes = Vec::new();
        if t.host.root_srvs.contains(&leonida_shader::emit::SLOT_MEMORY) {
            notes.push("reads title memory by address too: those reads are not listed".to_owned());
        }
        if t.host.root_srvs.contains(&leonida_shader::emit::SLOT_STRIDES) {
            notes.push("picks buffers from the view heap by index too: only those user data names are listed".to_owned());
        }
        // A host copy at a title address: its buffer and the address's
        // offset there.
        let copy_at = |s: &crate::shadow::Shadow, address: u64| -> (ID3D12Resource, u64, String, u64) {
            // SAFETY: a live buffer.
            let base = unsafe { s.buffer.GetGPUVirtualAddress() };
            let what = format!("copy {} {}", s.id(), s.placement());
            (s.buffer.clone(), s.gpu(address) - base, what, s.left(address))
        };
        // A buffer view's host bytes: the copy the slot's making finds.
        let buffer_view = |view: &View| -> Option<(u64, u64, Host)> {
            let (address, len) = crate::descriptor::host::buffer_range(view)?;
            let host = match crate::descriptor::host::buffer_copy(view) {
                Some((s, a, _)) => Ok(copy_at(&s, a)),
                None if len == 0 => Err("an empty view".to_owned()),
                None => Err("no host copy".to_owned()),
            };
            Some((address, len, host))
        };
        // (name, title address, view bytes if known, host)
        let mut base: Vec<(String, u64, Option<u64>, Host)> = Vec::new();
        for (views, what) in [(&stage.root_cbvs, "cbv"), (&stage.root_srvs, "srv"), (&stage.root_uavs, "uav")] {
            for &(slot, _) in views {
                if slot >= leonida_shader::emit::sites::SLOT_RTAS {
                    continue;
                }
                let name = format!("root{slot} {what}");
                let Some(&Root::View(address, size)) = self.roots_ref(false).get(usize::from(slot)) else {
                    notes.push(format!("{name}: not set"));
                    continue;
                };
                if crate::shadow::in_null_page(address) {
                    notes.push(format!("{name} {address:#x}: a null address (a buffer of zeros)"));
                    continue;
                }
                let block = self
                    .upload_blocks
                    .iter()
                    .find(|b| b.start <= address && address - b.start < b.len);
                let host: Host = match block {
                    // A view inside a block the list handed out: the
                    // block's bytes in the list's upload memory.
                    Some(UploadBlock { start, len, copy: Some((buffer, offset, gpu)) })
                        if what != "uav" && (what == "srv" || (gpu + address - start) % 256 == 0) =>
                    {
                        let into = address - start;
                        Ok((buffer.clone(), offset + into, "list upload block".to_owned(), len - into))
                    }
                    Some(UploadBlock { copy: None, .. }) if what != "uav" => {
                        Err("in a list upload block not yet copied".to_owned())
                    }
                    _ => match crate::shadow::find(address, 1) {
                        None => Err("no host copy".to_owned()),
                        // A root constant view not on 256 bytes of a copy
                        // the GPU does not own: filled in scratch (`root_view`).
                        Some(s) if what == "cbv" && s.gpu(address) % 256 != 0 && !s.owned() => Err(
                            "constants not on 256 bytes of their copy: filled from title memory into list scratch at \
                             submission"
                                .to_owned(),
                        ),
                        Some(s) => Ok(copy_at(&s, address)),
                    },
                };
                base.push((name, address, (size != 0).then_some(size), host));
            }
        }
        for u in t.used.iter().filter(|u| u.root == RootType::Table && u.kind != ResourceType::Sampler) {
            let kind = format!("{:?}", u.kind).to_ascii_lowercase();
            let name = format!("s{}+{} {kind}", u.slot, u.table_offset_dwords);
            let Some(Root::Table(table)) = self.roots_ref(false).get(usize::from(u.slot)) else {
                notes.push(format!("{name}: table not set"));
                continue;
            };
            match crate::descriptor::view(table + u64::from(u.table_offset_dwords) * 4) {
                None => notes.push(format!("{name}: no view in the title's slot")),
                Some(View::Constant(address, size)) => {
                    let len = u64::from(size);
                    let on_card = crate::shadow::find(address, len).filter(|s| {
                        let (a, end) = (address as usize, (address + len) as usize);
                        (crate::host::late()
                            && crate::host::flights_write(a, end)
                            && !s.writes_stay()
                            && crate::host::flights_write_only(s, a, end))
                            || ((crate::regions::owned(a, size as usize) || crate::pieces::holds(address, len))
                                && s.owned())
                    });
                    let host = match on_card {
                        // Copied on the card from its host copy, on the list.
                        Some(s) => Ok(copy_at(&s, address)),
                        None => Err("constants: filled from title memory into list scratch at submission".to_owned()),
                    };
                    base.push((name, address, Some(len), host));
                }
                Some(view) => {
                    if let Some((address, len, host)) = buffer_view(&view) {
                        base.push((name, address, Some(len), host));
                    }
                }
            }
        }
        // User data that names a slot of the view heap holding a buffer
        // view (as the op record reads them).
        let heap = (self.heaps[0] != 0).then(|| crate::descriptor::heap(self.heaps[0] as This));
        for u in &t.host.user_data {
            if let RootType::Other(_) = u.root {
                continue;
            }
            let v = self.user_value(false, u.slot, u.root, u.dword);
            let index = if u.root == RootType::Table { v / 32 } else { v };
            let Some(view) = heap.and_then(|h| h.handle(index)).and_then(crate::descriptor::view) else {
                continue;
            };
            if let Some((address, len, host)) = buffer_view(&view) {
                base.push((format!("u{} heap slot {index}", u.index), address, Some(len), host));
            }
        }
        // The host side of the bytes `by` past a view's first.
        let shift = |host: &Host, by: u64| -> Host {
            match host.clone()? {
                (_, _, what, left) if by >= left => Err(format!("{what}: {by:#x} is past the bytes it holds ({left:#x})")),
                (buffer, offset, what, left) => Ok((buffer, offset + by, what, left - by)),
            }
        };
        let mut views: Vec<ByteView> = base
            .iter()
            .map(|(name, address, len, host)| ByteView {
                label: name.clone(),
                address: *address,
                // A view of unknown length: its first 128 bytes.
                len: len.unwrap_or(128).min(crate::capture::BYTES_SLOT),
                note: len.map(|l| format!("view {l:#x}")).unwrap_or_default(),
                host: host.clone(),
            })
            .collect();
        let named = |n: &str| base.iter().find(|b| b.0.split(' ').next() == Some(n));
        // `len` bytes of a view from byte `by`, in pieces of what one read
        // holds.
        let pieces = |views: &mut Vec<ByteView>, label: &str, note: String, address: u64, host: &Host, by: u64, len: u64| {
            const PIECE: u64 = 128;
            for at in (0..len).step_by(PIECE as usize) {
                views.push(ByteView {
                    label: if at == 0 { label.to_owned() } else { format!("{label} +{at:#x}") },
                    address: address.wrapping_add(by + at),
                    len: (len - at).min(PIECE),
                    note: if at == 0 { note.clone() } else { String::new() },
                    host: shift(host, by + at),
                });
            }
        };
        for f in follows {
            if let Some(pick) = &f.pick {
                let spec = format!("heap@{}", f.source);
                let Some(u) = t
                    .host
                    .user_data
                    .iter()
                    .find(|u| u.index == pick.user && !matches!(u.root, RootType::Other(_)))
                else {
                    notes.push(format!("{spec}: the program has no such user data"));
                    continue;
                };
                let v = u64::from(self.user_value(false, u.slot, u.root, u.dword));
                let slot = v & pick.slot_mask;
                let picked = heap
                    .and_then(|h| h.handle(slot as u32))
                    .and_then(crate::descriptor::view)
                    .and_then(|view| buffer_view(&view));
                let Some((address, len, host)) = picked else {
                    notes.push(format!("{spec}: value {v:#x}, heap slot {slot} holds no buffer view"));
                    continue;
                };
                let by = ((v >> pick.shift) & pick.element_mask).wrapping_mul(f.scale);
                let note = format!(
                    "value {v:#x}: heap slot {slot}, view {address:#x} of {len:#x} bytes, from byte {by:#x}{}",
                    if by >= len { ", past its end" } else { "" }
                );
                pieces(&mut views, &spec, note, address, &host, by, f.len);
                continue;
            }
            let mut spec = format!("{}@{}.{}", f.target, f.source, f.word);
            if f.shift != 0 {
                spec.push_str(&format!(">>{}", f.shift));
            }
            if f.mask != u64::from(u32::MAX) {
                spec.push_str(&format!("&{}", f.mask));
            }
            spec.push_str(&format!("*{}", f.scale));
            if f.count != 1 {
                spec.push_str(&format!("^{}/{}", f.count, f.stride));
            }
            let Some(source) = named(&f.source) else {
                notes.push(format!("{spec}: the program reads no such view"));
                continue;
            };
            // `None`: the heap slot the value names (`slot@`).
            let target = if f.target == "slot" {
                None
            } else {
                let Some(target) = named(&f.target) else {
                    notes.push(format!("{spec}: the program reads no such view"));
                    continue;
                };
                Some(target)
            };
            // Per heap slot named, the elements that name it.
            let mut slots: std::collections::BTreeMap<u64, Vec<u64>> = std::collections::BTreeMap::new();
            let (mut spent, mut unreadable) = (0u64, 0u64);
            for e in 0..f.count {
                let at = e * f.stride + f.word * 4;
                let past = source.2.is_some_and(|l| at + 4 > l);
                if past && f.count > 1 {
                    notes.push(format!("{spec}: element {e} on is past the source view's end"));
                    break;
                }
                if f.count == 1 && target.is_some() {
                    views.push(ByteView {
                        label: format!("{} word {}", f.source, f.word),
                        address: source.1 + at,
                        len: 4,
                        note: if past { "past the view's end".to_owned() } else { String::new() },
                        host: shift(&source.3, at),
                    });
                }
                let mut word = [0u8; 4];
                if !crate::host::read_title((source.1 + at) as *const u8, &mut word) {
                    unreadable += 1;
                    continue;
                }
                let word = u64::from(u32::from_le_bytes(word));
                let by = ((word >> f.shift) & f.mask).wrapping_mul(f.scale);
                let Some(target) = target else {
                    slots.entry(by).or_default().push(e);
                    continue;
                };
                if spent + f.len > crate::capture::FOLLOW_MOST {
                    notes.push(format!("{spec}: elements from {e} on not read (more than the bytes one follow reads)"));
                    break;
                }
                spent += f.len;
                let note = format!(
                    "word {word:#x} -> {by:#x} into the view{}",
                    if target.2.is_some_and(|l| by >= l) { ", past its end" } else { "" }
                );
                let label = if f.count == 1 {
                    format!("{}@{}.{}", f.target, f.source, f.word)
                } else {
                    format!("{}@{}.{}[{e}]", f.target, f.source, f.word)
                };
                pieces(&mut views, &label, note, target.1, &target.3, by, f.len);
            }
            if unreadable > 0 {
                notes.push(format!("{spec}: the source's word is unreadable in {unreadable} element(s)"));
            }
            let view_heap = self
                .heaps
                .iter()
                .filter(|&&h| h != 0)
                .map(|&h| crate::descriptor::heap(h as This))
                .find(|h| !h.samplers());
            for (index, elements) in &slots {
                let mut named_by: Vec<String> = elements.iter().take(8).map(u64::to_string).collect();
                if elements.len() > 8 {
                    named_by.push(format!("and {} more", elements.len() - 8));
                }
                let what = match (u32::try_from(*index), view_heap) {
                    (Err(_), _) => "past any heap".to_owned(),
                    (_, None) => "no view heap set".to_owned(),
                    (Ok(index), Some(h)) => match h.host() {
                        Some(host) => host.describe_pick(index, h.handle(index)),
                        None => "the view heap has no host heap".to_owned(),
                    },
                };
                notes.push(format!(
                    "{spec}: heap slot {index} (named by {} element(s): {}): {what}",
                    elements.len(),
                    named_by.join(" ")
                ));
            }
        }
        (notes, views)
    }

    /// What a draw or dispatch runs, for the device-removed report of a
    /// build without diagnostics (`HostList::note_program`): its kind and
    /// the pipeline, whose name is its programs'.
    #[cfg(not(feature = "diagnostics"))]
    fn program_text(&self, kind: &str) -> String {
        match crate::pipeline::host_pipeline(self.pipeline as This) {
            Some(p) => format!("{kind} {}", p.name),
            None => kind.to_owned(),
        }
    }

    /// What a draw or dispatch runs, for the device-removed report
    /// (diagnostics): the pipeline, then per stage the user data it gets
    /// (with the view at that heap index, if one is), the host addresses
    /// of its root views and the views its tables name.
    #[cfg(feature = "diagnostics")]
    fn op_text(&self, kind: String, compute: bool) -> String {
        use std::fmt::Write;
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return kind;
        };
        let mut text = format!("{kind} {}", p.name);
        // What it draws into (a dispatch writes through its views below).
        if !compute {
            let described = |t: usize| {
                crate::resource::host_made(t as This).map(|r| {
                    // SAFETY: a live resource.
                    let d = unsafe { r.GetDesc() };
                    format!("{t:#x} {}x{} f{}", d.Width, d.Height, d.Format.0)
                })
            };
            let targets: Vec<String> = self.targets.iter().filter_map(|&t| described(t)).collect();
            let _ = write!(text, " targets {targets:?} depth {:?} state [{}]", described(self.depth), p.state);
            // The title's scissor and viewport at this draw (the first of
            // each): the title draws what it sees through a
            // portal (a window, from inside a room) under the portal's
            // rectangle, and the listing did not say which draws those are.
            if let Some(r) = self.scissors.first() {
                let _ = write!(text, " scissor [{} {} {} {}]", r.left, r.top, r.right, r.bottom);
            }
            if let Some(v) = self.viewports.first() {
                let _ = write!(
                    text,
                    " viewport [{} {} {} {} depth {}..{}]",
                    v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth
                );
            }
        }
        let views = (self.heaps[0] != 0)
            .then(|| crate::descriptor::heap(self.heaps[0] as This).host())
            .flatten();
        for stage in &p.stages {
            let t = stage.translated();
            let _ = write!(text, " | {}:", stage.shader.hash);
            for u in &t.host.user_data {
                let v = match u.root {
                    RootType::Other(kind) => self.host_word(compute, kind, u.slot, u.dword, None),
                    _ => self.user_value(compute, u.slot, u.root, u.dword),
                };
                let _ = write!(text, " u{}={v:#x}", u.index);
                let index = if u.root == RootType::Table { v / 32 } else { v };
                if let Some(slot) = views.and_then(|h| h.describe_slot(index)) {
                    let _ = write!(text, " [heap {index}: {slot}]");
                }
            }
            for &(slot, _) in stage.root_cbvs.iter().chain(&stage.root_srvs).chain(&stage.root_uavs) {
                if let Some(Root::View(address, _)) = self.roots_ref(compute).get(usize::from(slot)) {
                    let host = crate::shadow::find(*address, 1)
                        .map(|s| (s.gpu(*address), s.left(*address)));
                    let _ = write!(text, " root{slot}={address:#x} host {host:#x?}");
                }
            }
        }
        let _ = write!(text, " tables {:?}", self.reads(compute));
        let _ = write!(text, " {{mem {}}}", self.placements(&kind, compute).join(","));
        // The timing run's slowest programs: everything they bind, said in
        // the report (`crate::copystat::where_wanted`).
        if crate::host::timing_run()
            && let Some(key) = crate::copystat::where_wanted(&text)
        {
            crate::copystat::where_note(key, self.where_text(&kind, compute));
        }
        text
    }

    /// `LEONIDA_WATCH_PICKS` (`crate::pickwatch`): for a stage of `p` that
    /// is the watched program, the slots it picks by the indices in its
    /// table, each with what the host heap holds there now, and the four
    /// floats of its constants.
    #[cfg(feature = "diagnostics")]
    fn watch_picks(&self, p: &HostPipeline, compute: bool) {
        use crate::pickwatch;
        let Some(w) = pickwatch::wanted() else { return };
        if self.heaps[0] == 0 {
            return;
        }
        let heap = crate::descriptor::heap(self.heaps[0] as This);
        let Some(host) = heap.host() else { return };
        // The view the listing names `s<slot>+<dword>`.
        let named = |(slot, dword): pickwatch::Named| match self.roots_ref(compute).get(usize::from(slot)) {
            Some(&Root::Table(table)) => crate::descriptor::view(table + u64::from(dword) * 4),
            _ => None,
        };
        for stage in &p.stages {
            let program = stage.shader.hash.to_string();
            if !program.starts_with(&w.hash) {
                continue;
            }
            let t = stage.translated();
            let Some(u) = t.host.user_data.iter().find(|u| u.index == w.user) else { continue };
            let offset = match u.root {
                RootType::Other(kind) => self.host_word(compute, kind, u.slot, u.dword, None),
                _ => self.user_value(compute, u.slot, u.root, u.dword),
            };
            let Some(View::Placed(_, _, desc)) = named(w.heap_view) else { continue };
            let table = (u64::from(desc[10]) | u64::from(desc[11]) << 32) + u64::from(offset);
            for &at in &w.offsets {
                let Some(slot) = pickwatch::peek::<u32>(table + u64::from(at)) else { continue };
                let handle = heap.handle(slot);
                if pickwatch::pick_changed(table, at, slot, host.pick_key(slot, handle)) {
                    pickwatch::say_pick(&program, table, at, slot, &host.describe_pick(slot, handle));
                }
            }
            // The floats' view: constants, or a buffer view (the glass reads
            // them from the first record of a buffer view of its draw).
            let floats_at = w.constants.and_then(|(view, byte)| {
                let address = match named(view)? {
                    View::Constant(address, _) => address,
                    view => crate::descriptor::host::buffer_range(&view)?.0,
                };
                Some(address + u64::from(byte))
            });
            if let Some(at) = floats_at
                && let Some(values) = pickwatch::peek::<[f32; 4]>(at)
            {
                pickwatch::floats(&program, table, values);
            }
        }
    }

    /// The heap of the element stride table of the bound view heap
    /// ([`leonida_shader::emit::SLOT_STRIDES`]; diagnostics).
    #[cfg(feature = "diagnostics")]
    fn strides_heap(&self) -> Option<String> {
        let heap = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())?;
        Some(crate::host::heap_kind(heap.host()?.strides_buffer()?))
    }

    /// Everything a command binds, for the timing run's report on the
    /// slowest programs (diagnostics): the command (group counts of a
    /// dispatch; an indirect one's arguments are the card's, written
    /// before it runs, and are not read here), then per stage its root
    /// views and the views its tables name, each with the title range, the
    /// host copy's range and placement ([`crate::shadow::Shadow::placement`])
    /// and the heap its buffer was made in, whether the program may write
    /// it, textures with their size and heap; our directory of title memory
    /// by address with what it numbers, our fault notes and stride table;
    /// a draw's vertex and index buffers.
    #[cfg(feature = "diagnostics")]
    fn where_text(&self, kind: &str, compute: bool) -> String {
        use std::fmt::Write;
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return format!("{kind}: no host pipeline");
        };
        let copy = |s: &crate::shadow::Shadow| {
            let (start, len) = s.span();
            format!(
                "copy {start:#x}+{len:#x} {} {}{}",
                s.placement(),
                crate::host::heap_kind(&s.buffer),
                if s.writes_pending() { " (shader writes pending)" } else { "" }
            )
        };
        let texture = |r: This| {
            crate::resource::host_made(r).map(|t| {
                // SAFETY: a live resource.
                let d = unsafe { t.GetDesc() };
                format!(
                    "texture dim {} {}x{}x{} mips {} f{} {}",
                    d.Dimension.0,
                    d.Width,
                    d.Height,
                    d.DepthOrArraySize,
                    d.MipLevels,
                    d.Format.0,
                    crate::host::heap_kind(t)
                )
            })
        };
        let mut text = format!("{kind} {}", p.name);
        for stage in &p.stages {
            let t = stage.translated();
            let _ = write!(text, " | {}: stores {} stores-by-address {}", stage.shader.hash, t.stores, t.stores_by_address);
            if t.host.root_srvs.contains(&leonida_shader::emit::SLOT_MEMORY) {
                let _ = write!(text, "; reads title memory by address: {}", crate::memory::where_text());
            }
            if t.host.root_srvs.contains(&leonida_shader::emit::SLOT_STRIDES) {
                let _ = write!(
                    text,
                    "; picks buffers from the view heap by index (any buffer view of the heap; not listed), stride table {}",
                    self.strides_heap().unwrap_or_else(|| "none".into())
                );
            }
            for (views, what) in [(&stage.root_cbvs, "cbv"), (&stage.root_srvs, "srv"), (&stage.root_uavs, "uav (written)")] {
                for &(slot, _) in views {
                    if slot >= leonida_shader::emit::sites::SLOT_RTAS {
                        continue;
                    }
                    match self.roots_ref(compute).get(usize::from(slot)) {
                        Some(&Root::View(address, size)) => {
                            let host = crate::shadow::find(address, 1).map(|s| copy(&s)).unwrap_or_else(|| "no copy".into());
                            let _ = write!(text, "; root {slot} {what} {address:#x} size {size:#x}: {host}");
                        }
                        _ => {
                            let _ = write!(text, "; root {slot} {what} not set");
                        }
                    }
                }
            }
            for u in t.used.iter().filter(|u| u.root == RootType::Table && u.kind != ResourceType::Sampler) {
                let Some(Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
                    let _ = write!(text, "; table {}+{} {:?} not set", u.slot, u.table_offset_dwords, u.kind);
                    continue;
                };
                let view = crate::descriptor::view(table + u64::from(u.table_offset_dwords) * 4);
                let what = match &view {
                    None => "no view".to_owned(),
                    Some(View::Constant(address, size)) => format!("constants {address:#x} size {size:#x} (scratch: up)"),
                    Some(v) => match crate::descriptor::host::buffer_copy(v) {
                        Some((s, address, len)) => format!("buffer {address:#x} size {len:#x}: {}", copy(&s)),
                        None => match v {
                            View::Shader(r, _) | View::Unordered(r, ..) => {
                                texture(*r as This).unwrap_or_else(|| describe(Some(v)))
                            }
                            _ => describe(Some(v)),
                        },
                    },
                };
                let written = matches!(view, Some(View::Unordered(..)) | Some(View::Placed(true, ..)));
                let _ = write!(
                    text,
                    "; table {}+{} {:?}{}: {what}",
                    u.slot,
                    u.table_offset_dwords,
                    u.kind,
                    if written { " (written)" } else { "" }
                );
            }
        }
        if !compute {
            for (slot, v) in self.vertex.iter().enumerate() {
                if p.slots & 1 << slot != 0 && v.address != 0 {
                    let host = crate::shadow::find(v.address, u64::from(v.size.max(1)))
                        .map(|s| copy(&s))
                        .unwrap_or_else(|| "no copy".into());
                    let _ = write!(text, "; vertex {slot} {:#x} size {:#x}: {host}", v.address, v.size);
                }
            }
            if kind.starts_with("indexed") {
                let host = crate::shadow::find(self.index.address, u64::from(self.index.size.max(1)))
                    .map(|s| copy(&s))
                    .unwrap_or_else(|| "no copy".into());
                let _ = write!(text, "; index {:#x} size {:#x}: {host}", self.index.address, self.index.size);
            }
            for &t in &self.targets {
                if let Some(d) = texture(t as This) {
                    let _ = write!(text, "; target {d}");
                }
            }
            if let Some(d) = texture(self.depth as This) {
                let _ = write!(text, "; depth {d}");
            }
        }
        text
    }

    /// Where the buffer memory a command reads lives (diagnostics, for the
    /// timing run's sums by placement, `crate::copystat`): for its root
    /// views, vertex and index buffers and the buffer views of its tables,
    /// each host copy's [`crate::shadow::Shadow::placement`], and "up" for
    /// constant buffer views of tables (filled in scratch memory, or on the
    /// card behind flights). Views picked by index from the heap are not
    /// looked at.
    #[cfg(feature = "diagnostics")]
    fn placements(&self, kind: &str, compute: bool) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        let mut add = |what: &'static str| {
            if !out.contains(&what) {
                out.push(what);
            }
        };
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return Vec::new();
        };
        for stage in &p.stages {
            // Our own buffers of a program that reads title memory by
            // address or picks buffers from the heap by index.
            let host = &stage.translated().host;
            if host.root_srvs.contains(&leonida_shader::emit::SLOT_MEMORY) {
                match crate::memory::directory_in_pc() {
                    Some(true) => add("dir-pc"),
                    Some(false) => add("dir-card"),
                    None => {}
                }
            }
            if host.root_uavs.contains(&leonida_shader::emit::SLOT_FAULTS) {
                add("faults-pc");
            }
            if host.root_srvs.contains(&leonida_shader::emit::SLOT_STRIDES)
                && self.strides_heap().is_some_and(|h| h.contains("PC memory"))
            {
                add("strides-pc");
            }
            for &(slot, _) in stage.root_cbvs.iter().chain(&stage.root_srvs).chain(&stage.root_uavs) {
                if let Some(Root::View(address, _)) = self.roots_ref(compute).get(usize::from(slot))
                    && let Some(s) = crate::shadow::find(*address, 1)
                {
                    add(s.placement());
                }
            }
            for u in stage.translated().used.iter().filter(|u| u.root == RootType::Table && u.kind != ResourceType::Sampler) {
                let Some(Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
                    continue;
                };
                match crate::descriptor::view(table + u64::from(u.table_offset_dwords) * 4) {
                    Some(View::Constant(..)) => add("up"),
                    Some(view) => {
                        if let Some((s, _, _)) = crate::descriptor::host::buffer_copy(&view) {
                            add(s.placement());
                        }
                    }
                    None => {}
                }
            }
        }
        if !compute {
            for (slot, v) in self.vertex.iter().enumerate() {
                if p.slots & 1 << slot != 0
                    && v.address != 0
                    && let Some(s) = crate::shadow::find(v.address, u64::from(v.size.max(1)))
                {
                    add(s.placement());
                }
            }
            if kind.starts_with("indexed")
                && let Some(s) = crate::shadow::find(self.index.address, u64::from(self.index.size.max(1)))
            {
                add(s.placement());
            }
        }
        out
    }

    /// Runs a mesh dispatch of `x` groups on the host (the title's mesh
    /// programs are one-dimensional).
    pub(crate) fn dispatch_mesh(&mut self, list: &HostList, x: u32) {
        if self.into_a_lamps_map(list) || self.masked_out(list) {
            return;
        }
        // More than 65,535 groups in a dimension is undefined on the host
        // (D3D12's limit); cut to that, said once.
        let asked = x;
        let x = if x > 65_535 {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(groups = x, "a mesh dispatch over 65,535 groups is cut to 65,535"));
            65_535
        } else {
            x
        };
        #[cfg(feature = "diagnostics")]
        self.trace("mesh", x, 0);
        // (Alone for a lost card's report, `crate::meshfence`.)
        let turn = if self.pipeline == 0 {
            crate::meshfence::Turn::Free
        } else {
            crate::meshfence::turn(list, || crate::pipeline::hashes(self.pipeline as This))
        };
        if turn != crate::meshfence::Turn::Free {
            crate::meshfence::barrier(list);
        }
        let ran = self.prepare_for(list, false, true)
            && {
                {
                    #[cfg(feature = "diagnostics")]
                    list.note_op(|| self.op_text(format!("mesh {x}"), false));
                    #[cfg(not(feature = "diagnostics"))]
                    list.note_program(|| self.program_text("mesh"));
                    // (As the title asked for them: before the cut.)
                    list.list.asks_groups(self.host_pipeline, asked, || {
                        crate::pipeline::host_pipeline(self.pipeline as This).map_or_else(String::new, |p| p.name.clone())
                    });
                    #[cfg(feature = "diagnostics")]
                    self.draw_bytes(list, None);
                    #[cfg(feature = "diagnostics")]
                    let cells = self.cells_before(list);
                    #[cfg(feature = "diagnostics")]
                    let recorded = self.record_before(list, false, || format!("mesh {x}"));
                    let _work = crate::phasework::enter(crate::phasework::Kind::CardDraw);
                    let held = list.list.twins_held();
                    // SAFETY: an open list with everything set.
                    unsafe { list.list.DispatchMesh(x, 1, 1) };
                    if crate::pipeline::is_pair(self.pipeline as This) {
                        crate::pairdrawn::drawn(false);
                    }
                    if turn == crate::meshfence::Turn::Alone {
                        crate::meshfence::barrier(list);
                    }
                    // (`crate::barriers::twins`: the title's draws write no texture its barriers left for reads)
                    if held {
                        list.list.twins_held_on();
                    }
                    #[cfg(feature = "diagnostics")]
                    crate::passrec::after(list, recorded);
                    #[cfg(feature = "diagnostics")]
                    self.cells_after(list, cells);
                    #[cfg(feature = "diagnostics")]
                    self.note_views(list, false, None);
                    crate::counts::add(crate::counts::Of::Drawn);
                    true
                }
            };
        if self.alone.asks() {
            return;
        }
        self.queried(list, ran);
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            count_listed(self.pipeline as This);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }

    fn roots_ref(&self, compute: bool) -> &Vec<Root> {
        if compute {
            &self.compute
        } else {
            &self.graphics
        }
    }

    /// The host slot of the title's slot that the table entry `u` names,
    /// made from the title's record, and the memory of its view made
    /// readable for the draw.
    fn table_entry(&self, list: &HostList, u: &UsedResource, compute: bool) {
        let Some(Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
            return;
        };
        let handle = table + u64::from(u.table_offset_dwords) * 4;
        let Some(heap) = self.heap_of(handle) else {
            return;
        };
        let (Some(host), Some(index)) = (heap.host(), heap.index(handle)) else {
            return;
        };
        #[cfg(feature = "diagnostics")]
        crate::nullviews::clear();
        if let Some(view) = host.mirror(index, handle, true) {
            // Why the slot reads nothing: as made now, or as made before.
            #[cfg(feature = "diagnostics")]
            {
                let now = crate::nullviews::last();
                let why = if now != 0 { now } else { host.null_why(index) };
                crate::nullviews::note(why, u.slot, u.table_offset_dwords, &view);
            }
            readable(list, u.kind, &view, None);
            #[cfg(feature = "diagnostics")]
            if crate::descriptor::host::is_texture_view(&view) {
                crate::texlevels::bind(std::ptr::from_ref(list) as usize, handle);
            }
        }
    }

    /// Whether the table entry `u` names lies at or past the host heap's
    /// count: the title's slot there has no host slot of its own.
    fn past_host(&self, u: &UsedResource, compute: bool) -> bool {
        let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
            return false;
        };
        let end = table + u64::from(u.table_offset_dwords) * 4;
        let Some(heap) = self.heap_of(table) else {
            return false;
        };
        let (Some(host), Some(index)) = (heap.host(), heap.index(end)) else {
            return false;
        };
        index >= host.count()
    }

    /// For a stage that reads no table through lists: the host slots of
    /// the entries `used` names in sampler tables, made from the title's
    /// records. (The translator reads every view descriptor of a table
    /// through the stage's lists; such a stage reads samplers alone through
    /// its tables.)
    fn sampler_tables(&self, list: &HostList, used: &[UsedResource], compute: bool) {
        #[cfg(feature = "diagnostics")]
        let _whole = {
            use crate::descriptor::host::drawstat;
            drawstat::span(drawstat::TABLES, drawstat::TABLES_T)
        };
        // (The plan's entries read through tables.)
        for u in used {
            let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
                continue;
            };
            if self.heap_of(table).is_some_and(|h| h.samplers()) && !self.past_host(u, compute) {
                self.table_entry(list, u, compute);
            }
        }
    }

    /// The view tables the stage of `t` reads, as lists of host view slots
    /// in the host list's scratch memory ([`Built`]). Returns the handle of
    /// the raw view of the scratch chunk that holds them (`t<SLOT_TABLES>`)
    /// and puts into `made`, by root parameter, each table's user-data
    /// dword: its list's byte offset in the chunk times 8. None if the stage
    /// cannot run (no view heap, a table nothing described, no scratch
    /// memory, no single slot); `made` is then as it was. `plan`: the
    /// stage's tables, as its host pipeline laid them out.
    fn table_lists(
        &mut self,
        list: &HostList,
        t: &crate::pipeline::Translated,
        stage: &crate::pipeline::host::Stage,
        compute: bool,
        made: &mut Vec<(u8, u32)>,
    ) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
        #[cfg(feature = "diagnostics")]
        use crate::descriptor::host::drawstat;
        #[cfg(feature = "diagnostics")]
        let _whole = (drawstat::span(drawstat::TABLES, drawstat::TABLES_T), drawstat::span(drawstat::LIST_BINDS, drawstat::LIST_T));
        let mut words = std::mem::take(&mut self.scratch.words);
        let mut starts = std::mem::take(&mut self.scratch.starts);
        let mut selected = std::mem::take(&mut self.scratch.selected);
        words.clear();
        starts.clear();
        let lists = (&mut words, &mut starts, &mut selected);
        let handle = self.stage_lists(list, t, stage, compute, made, lists);
        self.scratch.words = words;
        self.scratch.starts = starts;
        self.scratch.selected = selected;
        #[cfg(feature = "diagnostics")]
        if handle.is_none() {
            drawstat::add(drawstat::LIST_DROPPED, 1);
        }
        handle
    }

    /// [`State::table_lists`], with the bind's vectors: the words of the
    /// stage's own lists, where it reads each table's list, the entries a
    /// table selects.
    ///
    /// A table's list is built at the first bind that reads it and found at
    /// later ones ([`State::stand`]). The stage reads it as it is, unless it
    /// is shown the unsigned twin of a view at an entry (`crate::halves`),
    /// reads an entry named by its bytes' place that its program does not
    /// take so ([`bytes_word`]), or names or selects an entry at or past the
    /// table's size: then it reads a list of its own, made at this bind, the
    /// table's with the twins and those entries' views in place and the null
    /// slot past the table's end.
    ///
    /// The stage reads its lists through one raw view of a scratch chunk: a
    /// list that lies in another chunk than the bind's is copied into it,
    /// its words only, and lies there from then on.
    fn stage_lists(
        &mut self,
        list: &HostList,
        t: &crate::pipeline::Translated,
        stage: &crate::pipeline::host::Stage,
        compute: bool,
        made: &mut Vec<(u8, u32)>,
        (words, starts, selected): (&mut Vec<u32>, &mut Vec<Placed>, &mut Vec<u32>),
    ) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
        let _work = crate::phasework::enter(crate::phasework::Kind::Tables);
        let plan = &stage.plan;
        // Lists read through root constant buffers lie on 256 bytes each; those made here do where
        // this stage or another of the pipeline reads them so.
        let (rooted, aligned) = (plan.table_lists, plan.aligned_lists);
        // And hold no shifts where a replacement stands in for the program.
        let plain = plan.plain_words;
        #[cfg(feature = "diagnostics")]
        use crate::descriptor::host::drawstat;
        let Some(heap) = (match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        }) else {
            once!("draw: dropped, a stage reads its tables through lists without a bound view heap");
            return None;
        };
        let host = heap.host()?;
        let heap_key = std::ptr::from_ref(heap) as usize;
        let staged_here = crate::descriptor::stage::region_in(&host.heap);
        // Live from here, before any look at a staged view
        // (`crate::descriptor::stage::Live`): what the lists name and made
        // readable stands while the state stays live.
        let live = self.live.begin();
        self.seen.begin(list, live);
        // The counts the lists stand under, before any record's slot is
        // loaded: a count that moves after this is found moved at the next
        // bind.
        let now = {
            let moved = crate::descriptor::stage::moved();
            self.seen.refreshes_now(list);
            self.seen.textures_now(list);
            self.seen.objects_now();
            Counts {
                moved,
                buffers: self.seen.buffers_emptied,
                textures: self.seen.textures_emptied,
                objects: self.seen.objects_emptied,
            }
        };
        if self.staged_memo.enabled() {
            self.staged_memo.sync(StagedScope {
                heap_key,
                list_id: list.id(),
                live_serial: live,
                moved: now.moved,
                seq: stagedmemo::told(),
            });
        }
        if !t.host.half_views.is_empty() {
            crate::halves::add(crate::halves::N::Binds, 1);
        }
        for table_plan in &plan.tables {
            let slot = table_plan.slot;
            let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(slot)) else {
                continue;
            };
            // A table of another heap (samplers): as without lists, its
            // entries' host slots made from the title's records. (The view
            // heap is the bound heap `heap_of` asks first, and the other
            // is a sampler heap: the table is of the view heap exactly
            // when it lies in it.)
            let Some(first) = heap.index(table) else {
                for u in &table_plan.used {
                    if !self.past_host(u, compute) {
                        self.table_entry(list, u, compute);
                    }
                }
                continue;
            };
            #[cfg(feature = "diagnostics")]
            drawstat::add(drawstat::LIST_TABLES, 1);
            let described = self.table_slots[usize::from(compute)]
                .get(usize::from(slot))
                .filter(|s| s.table == table)
                .map_or(Described::None, |s| s.described);
            let at = match described {
                Described::None => {
                    once!(
                        slot,
                        table = format_args!("{table:#x}"),
                        "descriptor table: a draw or dispatch reads one nothing described (not the table of its \
                         thread's last fill, not a persistent table), it is dropped"
                    );
                    crate::tablefill::add(crate::tablefill::N::Dropped, 1);
                    return None;
                }
                Described::Transient(_) => At::Slot(slot),
                Described::Persistent(i) => At::Persistent(i),
            };
            // The entries the stage reads beside those it names: those it
            // selects by a root constant, those it moves halves through (a
            // range of several views names only its first).
            let picks: &[u32] = if table_plan.indexed.is_empty() && table_plan.halves.last().is_none_or(|&k| k < LIST_MOST) {
                &table_plan.halves
            } else {
                selected.clear();
                selected.extend(table_plan.indexed.iter().map(|index| {
                    let constant = self.user_value(compute, index.constant_slot, RootType::Constants, index.constant_dword);
                    // The shader adds i32 byte offsets and shifts by 5.
                    index.byte_offset.wrapping_add(constant << index.shift) / 32
                }));
                selected.extend_from_slice(&table_plan.halves);
                selected.sort_unstable();
                selected.dedup();
                if selected.last().is_some_and(|&k| k >= LIST_MOST) {
                    once!(slot, "table entry: one selected past the most a list holds is not written");
                    selected.retain(|&k| k < LIST_MOST);
                }
                &selected[..]
            };
            let reads = Reads { named: &table_plan.named, bits: &table_plan.named_bits, picks, rooted: aligned, plain };
            let lent = self.lent.take().unwrap_or_default();
            let mut built = std::mem::replace(self.built_mut(compute, at), lent);
            let stood = self.stand(list, host, heap, heap_key, staged_here, (table, first, described), now, reads, &mut built);
            self.lent = Some(std::mem::replace(self.built_mut(compute, at), built));
            stood?;
            let reach = (table_plan.named.len() as u32).max(picks.last().map_or(0, |&k| k + 1));
            // The entries at which the shader is shown the unsigned twin of
            // a 16-bit float or signed view (`crate::halves`).
            let twins = if table_plan.half_dwords.is_empty() {
                Vec::new()
            } else {
                half_twins(heap, &self.live, table, &table_plan.half_dwords)
            };
            let built = self.built_ref(compute, at);
            let len = built.words.len();
            // The entries named by their bytes' place that the stage reads
            // and whose word its program takes as a slot alone
            // (`slot_views`): each with the class the layout names it as.
            let viewed = slot_views(crate::perf_flags::slot_views_asked(), built, table_plan.every_slot, &table_plan.slot_bits, &reads);
            // The constants the stage reads past their end ([`constend`]).
            let past: Vec<(u32, u32)> = constend::past(&built.sizes, &table_plan.constant_reads).collect();
            if twins.is_empty() && viewed.is_empty() && past.is_empty() && reach as usize <= len {
                let (chunk, offset) = built.lies(plain);
                starts.push(Placed { slot, source: Source::Table(at), len, chunk, offset });
            } else {
                if reach > built.count {
                    once!(
                        slot,
                        reach,
                        count = built.count,
                        "table entry: a stage names or selects one at or past the table's size, it reads the null \
                         slot"
                    );
                }
                let start = if aligned { words.len().next_multiple_of(ROOT_LIST_WORDS) } else { words.len() };
                words.resize(start, host.title_null());
                words.extend_from_slice(&built.words);
                words.resize(start + len.max(reach as usize), host.title_null());
                // Each twin made readable as the kind the layout names its
                // entry as. A place the layout does not name has no twin:
                // the title wrote no record there, and it reads the null
                // slot as in the table's list.
                let kinds: Vec<Option<ResourceType>> = twins
                    .iter()
                    .map(|(k, ..)| built.entries.iter().find(|&&e| e & crate::tablefill::INDEX == *k).map(|&e| entry_kind(e)))
                    .collect();
                if !twins.is_empty() {
                    crate::halves::add(crate::halves::N::Fresh, 1);
                }
                for ((k, view, twin), kind) in twins.iter().zip(kinds) {
                    let Some(kind) = kind else {
                        continue;
                    };
                    let word = self.twin_entry(list, host, heap_key, view, twin, kind)?;
                    if let Some(w) = words.get_mut(start + *k as usize) {
                        *w = word;
                    }
                }
                if table_plan.every_slot {
                    crate::tablefill::add(crate::tablefill::N::ByteViewsEvery, viewed.len() as u64);
                }
                for (k, kind) in viewed {
                    let word = self.view_entry(list, host, heap_key, table + u64::from(k) * 32, kind)?;
                    if let Some(w) = words.get_mut(start + k as usize) {
                        *w = word;
                    }
                }
                for (k, end) in past {
                    let word = self.ended_entry(list, host, heap_key, table + u64::from(k) * 32, end);
                    if let (Some(word), Some(w)) = (word, words.get_mut(start + k as usize)) {
                        *w = word;
                    }
                }
                starts.push(Placed { slot, source: Source::Own(start), len: words.len() - start, chunk: 0, offset: 0 });
            }
            // Diagnostics: the constant views in the heap view this stage
            // reads past their size (`crate::constcheck::read_past`).
            #[cfg(feature = "diagnostics")]
            if let Some(placed) = starts.last() {
                for &(dword, end, computed) in &table_plan.constant_reads {
                    let k = (dword / 8) as usize;
                    let word = match placed.source {
                        Source::Table(at) => self.built_ref(compute, at).words.get(k).copied(),
                        Source::Own(start) => words[start..start + placed.len].get(k).copied(),
                    };
                    if word.is_some_and(|w| w & leonida_shader::emit::CONSTANTS_IN_HEAP != 0)
                        && let Some(View::Constant(address, size)) = crate::descriptor::view(table + k as u64 * 32)
                    {
                        let place = (std::ptr::from_ref(t) as usize, slot, dword);
                        crate::constcheck::read_past(place, address, size, end, computed, || program_of(self.pipeline, t));
                    }
                }
            }
        }
        // A stage that reads no view table here still reads its view.
        let lone = starts.is_empty();
        if lone {
            words.push(host.title_null());
            starts.push(Placed { slot: 0, source: Source::Own(0), len: 1, chunk: 0, offset: 0 });
        }
        // The stage's own lists, together.
        if !words.is_empty() {
            let (chunk, offset) = self.put(list, heap_key, host, words, aligned, plain)?;
            for p in starts.iter_mut() {
                if let Source::Own(start) = p.source {
                    (p.chunk, p.offset) = (chunk, offset + start as u64 * 4);
                }
            }
        }
        // One chunk: that of the stage's own lists, written just now, else
        // that of the first table's list written in the stage's form. Lists
        // elsewhere, or not written so yet (chunk 0), are copied into
        // room taken for them together; if that room is in another chunk
        // (the list's scratch memory has gone on to its next), that chunk
        // is the bind's and the rest follow: three rounds at most, the
        // lists in the first chunk, then those in the second.
        let own = starts.iter().find(|p| matches!(p.source, Source::Own(_)));
        let mut target = own.or_else(|| starts.iter().find(|p| p.chunk != 0)).map_or(0, |p| p.chunk);
        for _ in 0..3 {
            // (with root constant buffers, also those not on their 256 bytes, each with room to the next)
            let apart =
                |p: &Placed| p.chunk == 0 || p.chunk != target || rooted && !p.offset.is_multiple_of(4 * ROOT_LIST_WORDS as u64);
            let room = |len: usize| if aligned { len.next_multiple_of(ROOT_LIST_WORDS) } else { len };
            let away: usize = starts.iter().filter(|p| apart(p)).map(|p| room(p.len)).sum();
            if away == 0 {
                break;
            }
            let (chunk, offset, to) = self.place(list, heap_key, host, away, aligned)?;
            let mut at = 0;
            for p in starts.iter_mut().filter(|p| apart(p)) {
                {
                    let from: &[u32] = match p.source {
                        Source::Table(table) => &self.built_ref(compute, table).words,
                        Source::Own(start) => &words[start..start + p.len],
                    };
                    // SAFETY: room for `away` words at `to`, of the list's
                    // scratch memory, which nothing else writes; `at` and
                    // the list's length are within it.
                    unsafe { write_words(host, &from[..p.len], to.add(at), plain) };
                    let named = (!plain && shiftcheck::on()).then(|| from[..p.len].to_vec());
                    if let Some(named) = named {
                        self.shifts_written.wrote(host, &named);
                    }
                }
                (p.chunk, p.offset) = (chunk, offset + at as u64 * 4);
                if let Source::Table(table) = p.source {
                    self.built_mut(compute, table).copied(plain, (p.chunk, p.offset));
                    crate::tablefill::add(crate::tablefill::N::Copied, 1);
                }
                at += room(p.len);
            }
            target = chunk;
        }
        if !plain && shiftcheck::on() {
            self.shifts_looked_at(host, compute, stage, &starts[..], words);
        }
        // Diagnostics: the lists' slots that show a destroyed object
        // (`crate::shows`).
        #[cfg(feature = "diagnostics")]
        if crate::shows::stale_any() {
            for p in starts.iter() {
                let list_words: &[u32] = match p.source {
                    Source::Table(table) => &self.built_ref(compute, table).words,
                    Source::Own(start) => &words[start..start + p.len],
                };
                crate::shows::listed(list_words, |slot| host.cpu(slot).ptr, || program_of(self.pipeline, t));
            }
        }
        let view = match self.list_views.get(&(heap_key, target)) {
            Some(&view) if starts.iter().all(|p| p.chunk == target) => view,
            _ => {
                once!("draw: dropped, a stage's table lists could not be put in one scratch chunk");
                return None;
            }
        };
        if !stage.table_lists.is_empty() || !stage.root_constants.is_empty() {
            self.root_lists(list, stage, host, compute, if lone { &[] } else { &starts[..] }, words)?;
        }
        if !lone {
            made.extend(starts.iter().map(|p| (p.slot, (p.offset * 8) as u32)));
        }
        Some(host.gpu_handle(view))
    }

    /// With `LEONIDA_PACKED_SHIFTS_CHECK`: the words of the lists at `starts` that `stage` reads, as its program
    /// takes them ([`shiftcheck`]).
    #[cold]
    fn shifts_looked_at(
        &self,
        host: &crate::descriptor::host::HostHeap,
        compute: bool,
        stage: &crate::pipeline::host::Stage,
        starts: &[Placed],
        own: &[u32],
    ) {
        for table in &stage.plan.tables {
            let Some(placed) = starts.iter().find(|p| p.slot == table.slot) else { continue };
            // (A list of the stage's own is the table's with some words of its own: the record is not looked at.)
            let (built, words) = match placed.source {
                Source::Table(at) => {
                    let built = self.built_ref(compute, at);
                    (Some(built), &built.words[..])
                }
                Source::Own(start) => (None, &own[start..start + placed.len]),
            };
            let bit = |bits: &[u64], k: usize| bits.get(k / 64).is_some_and(|w| w >> (k % 64) & 1 != 0);
            for (k, &word) in words.iter().enumerate() {
                let mut reads = table.constant_reads.iter().filter(|r| (r.0 / 8) as usize == k).peekable();
                let constants = reads.peek().is_some();
                let raw = reads.any(|r| r.2 != 0 || r.1 > leonida_shader::emit::CONSTANT_WINDOW);
                if !bit(&table.named_bits, k) && !constants {
                    continue;
                }
                let used = shiftcheck::Use {
                    named: table.named.get(k).copied().flatten(),
                    constants,
                    raw,
                    slot_alone: table.every_slot || bit(&table.slot_bits, k),
                };
                let of = || {
                    let built = built?;
                    let entry = built.at.get(k).and_then(|&n| usize::from(n).checked_sub(1));
                    let named = entry.and_then(|n| built.entries.get(n)).is_some_and(|&e| entry_kind(e) == ResourceType::Cbv);
                    let record = entry.and_then(|n| *built.records.get(n)?).and_then(crate::descriptor::view_from_words);
                    Some(shiftcheck::Of { constants: named, buffer: record.map(|v| !matches!(v, View::Constant(..)) && v.is_buffer()) })
                };
                shiftcheck::word(host, word, of, &used, (&stage.shader.hash, table.slot, k as u32));
            }
        }
    }

    /// Makes `built` the list of the view table at `table`, descriptor
    /// `first` of `heap`, as `described` lays it out, for a bind by a stage
    /// that reads the entries `reads`, under the counts `now` ([`Built`]).
    /// Where the list does not stand it is built: every entry's slot taken,
    /// the memory of those the stage reads made readable, but for the
    /// entries carried from the list of the fill before ([`Built`]), whose
    /// owed work is then done as a standing list's (and theirs alone: the
    /// build did the work of the entries it found). Where it
    /// stands, a staged slot that may have moved has every entry taken
    /// again, and a count moved leaves owed the work of the entries whose
    /// work lasted until it ([`Lasts`]); then, if any entry is owed, the
    /// work owed by the entries the stage reads is done, and nothing else
    /// is read. None (and the list not made) if the description gives no
    /// layout, an entry needs a single slot and none is free, or there is no
    /// scratch memory.
    #[allow(clippy::too_many_arguments)]
    fn stand(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap: &crate::descriptor::Heap,
        heap_key: usize,
        staged_here: bool,
        (table, first, described): (u64, u32, Described),
        now: Counts,
        reads: Reads<'_>,
        built: &mut Built,
    ) -> Option<()> {
        use crate::tablefill::{self, N};
        let writes = match described {
            Described::Persistent(i) => tablefill::writes(i),
            _ => 0,
        };
        let stands = built.made
            && built.part == self.part
            && built.list == list.id()
            && built.live == self.live.serial()
            && built.heap == heap_key
            && built.writes == writes;
        if crate::phasework::counting() {
            built.read_by(!stands, &reads);
        }
        // The entries with a record: those in the heap ([`entries_in`]).
        let in_heap = entries_in(heap, table);
        let title = |k: u32| (k < in_heap).then_some(first + k);
        let mode = transient::transient_mode();
        let batch = crate::perf_flags::table_read_batch() || mode != TransientMode::Off;
        // The records read together, in the entries' order, while `read` says
        // so (the vector goes back to the scratch at each normal end).
        let mut records = std::mem::take(&mut self.scratch.records);
        let mut read = false;
        let handle = |k: u32| table + u64::from(k) * 32;
        let _work = (!stands).then(|| crate::phasework::enter(crate::phasework::Kind::TableMade));
        'made: {
            if stands {
                break 'made;
            }
            // Built from the list of the fill before at this root slot
            // ([`Built`]), where that list would stand now but for the new
            // fill: it stood when this fill was bound, in the same part of
            // the title's list, host list, live serial and view heap, with
            // no staged slot moved since its words were taken, and the
            // layout is the same one and, read now, names the same entries.
            let layout = match described {
                Described::Transient(layout) => layout,
                _ => 0,
            };
            let prior = std::mem::take(&mut built.prior);
            let from_before = prior
                && layout != 0
                && built.layout == layout
                && built.part == self.part
                && built.list == list.id()
                && built.live == self.live.serial()
                && built.heap == heap_key
                && built.counts.moved == now.moved;
            use crate::phasework::Count;
            if !from_before {
                let why = if !prior || layout == 0 {
                    Count::NoneBefore
                } else if built.layout != layout {
                    Count::OtherLayout
                } else if built.counts.moved != now.moved {
                    Count::Moved
                } else {
                    Count::OtherList
                };
                crate::phasework::count(why, 1);
            }
            built.made = false;
            std::mem::swap(&mut built.entries, &mut built.before);
            std::mem::swap(&mut built.bytes, &mut built.before_bytes);
            built.entries.clear();
            built.bytes.clear();
            let count = tablefill::entries(described, &mut built.entries)?;
            if from_before
                && built.entries.len() == built.before.len()
                && (built.records.len() != built.entries.len()
                    || !sized_for(count, built.words.len(), built.at.len()))
            {
                // (Issue 3844: such a build wrote a record past the end.)
                once!(
                    entries = built.entries.len(),
                    records = built.records.len(),
                    words = built.words.len(),
                    at = built.at.len(),
                    count,
                    "descriptor tables: the list before is short of a record, a word or a place for some entry; built whole (said once)"
                );
            }
            if batch {
                let _work = crate::phasework::enter(crate::phasework::Kind::TableRecords);
                capture_records(table, in_heap, &built.entries, &mut records);
                read = true;
            }
            // The list of an earlier fill with the same records, where it
            // stands (`transient`).
            let mut again = None;
            if mode != TransientMode::Off && layout != 0 {
                let mut found = None;
                if staged_here
                    && transient::looked_for(count, built.entries.len())
                    && let Some(region) = crate::descriptor::stage::region()
                    && (mode != TransientMode::Reuse
                        || !crate::perf_flags::transient_learn()
                        || self.transient_tables.worth(layout))
                {
                    let scope = StagedScope {
                        heap_key,
                        list_id: list.id(),
                        live_serial: self.live.serial(),
                        moved: now.moved,
                        seq: stagedmemo::told(),
                    };
                    self.transient_tables.sync(self.part, scope);
                    let hash = TransientTableCache::hash(layout, count, &built.entries, &records);
                    found = self.transient_tables.lookup(hash, layout, count, &built.entries, &records);
                    let words = match (&found, mode) {
                        (Some(saved), TransientMode::Probe) => Some(saved.words.clone()),
                        _ => None,
                    };
                    again = Some((hash, region, words));
                }
                if let Some(saved) = found.filter(|_| mode == TransientMode::Reuse) {
                    built.copy_standing(saved);
                    break 'made;
                }
            }
            let could = from_before;
            let from_before = from_before
                && count == built.count
                && names_the_same(&built.entries, &built.before, built.records.len())
                && sized_for(count, built.words.len(), built.at.len());
            if could && !from_before {
                crate::phasework::count(Count::OtherNames, 1);
            }
            if !from_before {
                built.words.clear();
                built.words.resize(count.max(1) as usize, host.title_null());
                built.sizes.clear();
                built.sizes.resize(built.words.len(), 0);
                built.at.clear();
                built.at.resize(built.words.len(), 0);
                built.records.clear();
                built.records.resize(built.entries.len(), None);
            }
            // What lasted until a count that moved is owed again by a
            // carried entry, as by a standing list's below.
            let emptied = (built.counts.buffers, built.counts.textures) != (now.buffers, now.textures);
            let opened = built.counts.objects != now.objects;
            // Whether a word is another than the list before had there (the
            // draws recorded before read that list where it lies).
            let mut changed = !from_before;
            let (mut carried, mut next_bytes) = (0u64, 0);
            built.found.clear();
            if from_before {
                built.found.resize(built.words.len().div_ceil(64), 0);
            }
            let prefetches = read && staged_here && crate::perf_flags::stand_prefetch();
            for i in 0..built.entries.len() {
                if prefetches {
                    self.staged_memo.ahead(&records, i);
                }
                let e = built.entries[i];
                let k = e & tablefill::INDEX;
                let slot = k as TableSlot;
                let from = Slot { handle: handle(k), words: read.then(|| records[i]) };
                let record = title(k).map(|_| match from.words {
                    Some(words) => words,
                    // SAFETY: an entry of the table in the view heap, 32 bytes.
                    None => unsafe { (handle(k) as *const [u64; 4]).read_unaligned() },
                });
                // The entry of the list before, if its word was found from
                // this very record; and whether its word names bytes by
                // their place (the slots of those are in the entries' order).
                let same = match (&built.records[i], &record) {
                    (Some(a), Some(b)) if read => records_eq_nonzero(a, b),
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                };
                let before = (from_before && same).then(|| built.before[i]);
                let was_bytes = from_before && built.before_bytes.get(next_bytes) == Some(&slot);
                next_bytes += usize::from(was_bytes);
                // Carried: a staged view's slot or the null slot, bytes'
                // place, the place of constants the card reads in place.
                let carries = |old: u32| match Own::of(old) {
                    Own::None => true,
                    Own::Place => was_bytes || built.words[k as usize] & leonida_shader::emit::CONSTANTS_IN_HEAP != 0,
                    Own::View | Own::Refused => false,
                };
                let kept = match before {
                    Some(old) if carries(old) => {
                        #[cfg(feature = "diagnostics")]
                        self.carry_checked(list, title(k), host, heap_key, staged_here, handle(k), old, built.words[k as usize], was_bytes);
                        built.entries[i] = match Lasts::of(old) {
                            Lasts::Counts if emptied => old | OWED,
                            Lasts::Opening if opened => old | OWED,
                            _ => old,
                        };
                        if was_bytes {
                            built.bytes.push(slot);
                        }
                        carried += 1;
                        continue;
                    }
                    // A single slot of the list's own with a view of the
                    // record: taken again for the same record, as at a walk
                    // again. (A constant view's bytes are taken anew.)
                    Some(old) if Own::of(old) != Own::Place => Some((Own::of(old), built.words[k as usize])),
                    _ => None,
                };
                if from_before {
                    built.found[k as usize / 64] |= 1 << (k % 64);
                }
                // (Read once for the two: a write since moves the heap's count,
                // and the list is built again at the next bind.)
                let staged = title(k).and_then(|_| from.staged());
                let entry = match staged.as_ref().and_then(|r| bytes_word(list, host, r)) {
                    Some(word) => {
                        built.bytes.push(slot);
                        Entry { word, owed: false, lasts: Lasts::List, own: Own::Place }
                    }
                    None => {
                        self.list_entry(list, title(k), host, heap_key, staged_here, from, staged, entry_kind(e), reads.has(k), kept)?
                    }
                };
                changed |= entry.word != built.words[k as usize];
                built.words[k as usize] = entry.word;
                built.sizes[k as usize] = std::mem::take(&mut self.in_place_bytes);
                built.at[k as usize] = i as u16 + 1;
                built.records[i] = record;
                built.entries[i] = walked(e, &entry);
            }
            built.owe();
            if changed {
                let place = self.put(list, heap_key, host, &built.words, reads.rooted, reads.plain)?;
                built.written(reads.plain, place);
            }
            (built.part, built.list, built.live, built.heap, built.writes) =
                (self.part, list.id(), self.live.serial(), heap_key, writes);
            (built.counts, built.count, built.layout, built.made) = (now, count, layout, true);
            if let Some((hash, region, words)) = again {
                match words {
                    Some(found) => transient::compare(&found, &built.words),
                    // Retain the original counts and owed bits. A later hit may
                    // repeat a check, but cannot assume this draw completed it.
                    None => self.transient_tables.remember(hash, built, region, host.title_null(), &self.seen),
                }
            }
            tablefill::add(if matches!(described, Described::Persistent(_)) { N::BuiltPersistent } else { N::BuiltTransient }, 1);
            tablefill::add(N::Entries, built.entries.len() as u64);
            crate::phasework::count(Count::Entries, built.entries.len() as u32);
            crate::phasework::count(Count::Bytes, built.bytes.len() as u32);
            tablefill::add(N::Bytes, built.bytes.len() as u64);
            if !from_before {
                self.scratch.records = records;
                return Some(());
            }
            crate::phasework::count(Count::FromBefore, 1);
            crate::phasework::count(Count::Same, u32::from(!changed));
            crate::phasework::count(Count::Carried, carried as u32);
            tablefill::add(N::Carries, 1);
            tablefill::add(N::Carried, carried);
            tablefill::add(N::CarriesInPlace, u64::from(!changed));
            // (The work owed by the carried entries this stage reads: below,
            // as a standing list's; not that of the entries found anew,
            // whose work this build did.)
        }
        if built.counts.moved != now.moved {
            // Taken again by the function that built it: a word that changed
            // (a staged view's slot moved) is written with the rest anew, as
            // the draws recorded before read the list where it lies.
            tablefill::add(N::Retaken, 1);
            let mut changed = false;
            if batch {
                capture_records(table, in_heap, &built.entries, &mut records);
                read = true;
            }
            for (i, e) in built.entries.iter_mut().enumerate() {
                let k = *e & tablefill::INDEX;
                // (Bytes named by their place lie there for the run.)
                if built.bytes.contains(&(k as TableSlot)) {
                    continue;
                }
                let word = &mut built.words[k as usize];
                let kept = match Own::of(*e) {
                    Own::None => None,
                    own => Some((own, *word)),
                };
                let from = Slot { handle: handle(k), words: read.then(|| records[i]) };
                let staged = title(k).and_then(|_| from.staged());
                let entry =
                    self.list_entry(list, title(k), host, heap_key, staged_here, from, staged, entry_kind(*e), reads.has(k), kept);
                let Some(entry) = entry else {
                    built.made = false;
                    return None;
                };
                changed |= entry.word != *word;
                *word = entry.word;
                // (A constant view's place is kept: its bytes are noted already.)
                if let bytes @ 1.. = std::mem::take(&mut self.in_place_bytes) {
                    built.sizes[k as usize] = bytes;
                }
                *e = walked(*e, &entry);
            }
            built.owe();
            if changed {
                let Some(place) = self.put(list, heap_key, host, &built.words, reads.rooted, reads.plain) else {
                    built.made = false;
                    return None;
                };
                built.written(reads.plain, place);
            }
            built.counts = now;
            self.scratch.records = records;
            return Some(());
        }
        if built.counts != now {
            // What lasted until a count that moved is owed again: bits
            // emptied, a write lock on a buffer object opened.
            let emptied = (built.counts.buffers, built.counts.textures) != (now.buffers, now.textures);
            let opened = built.counts.objects != now.objects;
            if emptied {
                tablefill::add(N::Emptied, 1);
            }
            if opened {
                tablefill::add(N::Opened, 1);
            }
            for e in &mut built.entries {
                match Lasts::of(*e) {
                    Lasts::Counts if emptied => *e |= OWED,
                    Lasts::Opening if opened => *e |= OWED,
                    _ => {}
                }
            }
            built.owe();
            built.counts = now;
        }
        // Nothing owed by any entry: nothing to read.
        if built.owed == 0 {
            built.found.clear();
            if stands {
                tablefill::add(N::Found, 1);
                tablefill::add(N::Skipped, 1);
            }
            self.scratch.records = records;
            return Some(());
        }
        // The work owed by the entries this stage reads: those it names,
        // then those the bind selects beside them.
        let mut worked = 0;
        let mut work = |state: &mut Self, built: &mut Built, k: u32| {
            let i = usize::from(built.at[k as usize]) - 1;
            let e = built.entries[i];
            worked += 1;
            let words = match read {
                true => Some(records[i]),
                false => (batch && title(k).is_some()).then(|| crate::descriptor::record_words(handle(k))),
            };
            let from = Slot { handle: handle(k), words };
            if let Some(lasts) = state.read_entry(list, title(k), built.words[k as usize], from, entry_kind(e)) {
                built.entries[i] = e & !(OWED | 3 << LASTS_SHIFT) | (lasts as u32) << LASTS_SHIFT;
                built.owed -= 1;
                built.owing[k as usize / 64] &= !(1 << (k % 64));
            }
        };
        for at in 0..built.owing.len().min(reads.bits.len()) {
            let mut both = built.owing[at] & reads.bits[at] & !built.found.get(at).copied().unwrap_or(0);
            while both != 0 {
                work(self, built, at as u32 * 64 + both.trailing_zeros());
                both &= both - 1;
            }
        }
        for &k in reads.picks {
            if !reads.names(k) && built.owes(k) && !built.found.get(k as usize / 64).is_some_and(|w| w & 1 << (k % 64) != 0) {
                work(self, built, k);
            }
        }
        built.found.clear();
        self.scratch.records = records;
        if !stands {
            // (A list just built: not a bind of a standing list.)
        } else if worked == 0 {
            tablefill::add(N::Found, 1);
        } else {
            tablefill::add(N::Worked, 1);
            tablefill::add(N::WorkedEntries, worked);
        }
        Some(())
    }

    /// Diagnostics builds: the word a build finds
    /// for the record at `handle`, against `word`, which the list carries
    /// for it from the list before as entry `old`. Found as a build finds it
    /// for a stage that does not read the entry (a view not staged yet is
    /// made, nothing is made readable). The first differences are said.
    #[cfg(feature = "diagnostics")]
    #[allow(clippy::too_many_arguments)]
    fn carry_checked(
        &mut self,
        list: &HostList,
        title: Option<u32>,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        staged_here: bool,
        handle: u64,
        old: u32,
        word: u32,
        was_bytes: bool,
    ) {
        use crate::tablefill::{self, N};
        let staged = title.and_then(|_| crate::descriptor::staged_record(handle));
        let found = if was_bytes {
            staged.as_ref().and_then(|r| bytes_word(list, host, r))
        } else {
            let from = Slot { handle, words: None };
            self.list_entry(list, title, host, heap_key, staged_here, from, staged, entry_kind(old), false, None)
                .filter(|e| e.own == Own::of(old))
                .map(|e| e.word)
        };
        tablefill::add(N::CarryCompared, 1);
        if found == Some(word) {
            return;
        }
        // A slot of a set of views of per-frame memory that ended (a new
        // frame began, or the set was full): a build makes the view again
        // in the thread's new set, and the list's word shows the same view
        // until the list ends (`stage::moved`), as a standing list's does.
        let record = crate::descriptor::staged_record(handle);
        if !was_bytes && Own::of(old) == Own::None && crate::descriptor::stage::of_ended_set(word) {
            tablefill::add(N::CarrySetEnded, 1);
            return;
        }
        tablefill::add(N::CarryDifferent, 1);
        static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if SAID.fetch_add(1, Ordering::Relaxed) < 8 {
            tracing::warn!(
                handle = format_args!("{handle:#x}"),
                word = format_args!("{word:#x}"),
                found = ?found.map(|w| format!("{w:#x}")),
                was_bytes,
                own = Own::of(old) as u32,
                record = ?record.map(|r| format!("i {:#x} generation {:#x} carried {:x?}", r.i, r.generation, r.carried)),
                quick = ?record.as_ref().and_then(crate::descriptor::stage::quick).map(|q| format!("{:#x} carried {}", q.index, q.carried)),
                "table lists: a list carries for a record another word than a build finds (the first 8 are said)"
            );
        }
    }

    /// The memory of a list's entry made readable for a stage that reads
    /// it, at a bind after the one that took its slot: `word` is the list's
    /// word /// word for the record at `from`, an entry its layout names as `kind`,
    /// and stands ([`Built`]). Whether nothing is owed at its next read, and
    /// for how long: the list's bits say its staged slot is ready
    /// ([`Seen`]), or `readable` gave a steady answer. The view is the one
    /// the record names, found with nothing taken or made: a staged view at
    /// the slot the record gives with one load (`stage::quick`), else the
    /// record's own view. `title`: as for [`State::list_entry`].
    fn read_entry(
        &mut self,
        list: &HostList,
        title: Option<u32>,
        word: u32,
        from: Slot,
        kind: ResourceType,
    ) -> Option<Lasts> {
        use crate::descriptor::stage;
        if title.is_none() {
            return Some(Lasts::List);
        }
        let staged = from.staged();
        if self.staged_memo.enabled()
            && let Some(r) = &staged
            && let Some(region) = stage::region()
            && let Some((_texture, lasts)) = self.staged_memo.read_again(
                StagedMemo::key(r),
                region,
                word,
                &mut self.seen,
                |seen, n, texture| seen.ready(list, n, kind, texture),
            )
        {
            #[cfg(feature = "diagnostics")]
            {
                self.repeat_checked(list, r, !_texture);
                if let Some(n) = stage::numbered(word) {
                    self.kept_checked(list, r, n, kind, _texture);
                }
            }
            count_view(Sight::Repeat);
            return Some(lasts);
        }
        if let Some(r) = staged
            && let Some(q) = stage::quick(&r)
            && q.index == word
            && let Some(n) = stage::numbered(word)
        {
            if self.seen.named.test(n)
                && let Some(lasts) = self.seen.ready(list, n, kind, q.texture)
            {
                #[cfg(feature = "diagnostics")]
                {
                    self.repeat_checked(list, &r, !q.texture);
                    self.kept_checked(list, &r, n, kind, q.texture);
                }
                count_view(Sight::Repeat);
                return Some(lasts);
            }
            if let Some(taken) = stage::find(&r, &self.live)
                && taken.index() == word
            {
                return match readable(list, kind, taken.view(), Some(&taken)) {
                    Some(steady) if self.seen.named.test(n) => {
                        self.seen.made_ready(list, n, steady);
                        Some(steady.lasts())
                    }
                    _ => None,
                };
            }
        }
        match from.view() {
            Some(View::Constant(..)) | None => Some(Lasts::List),
            Some(view) => readable(list, kind, &view, None).map(Steady::lasts),
        }
    }

    /// The list at `at` (a root slot's of graphics or of compute, or a
    /// persistent table's), made empty where there is none yet.
    fn built_mut(&mut self, compute: bool, at: At) -> &mut Box<Built> {
        match at {
            At::Slot(slot) => &mut self.table_slots[usize::from(compute)][usize::from(slot)].built,
            At::Persistent(i) => {
                let pool = &mut self.built_pool;
                self.persistent.entry(i).or_insert_with(|| pool.pop().unwrap_or_default())
            }
        }
    }

    /// The list at `at`, which [`State::built_mut`] has made.
    fn built_ref(&self, compute: bool, at: At) -> &Built {
        match at {
            At::Slot(slot) => &self.table_slots[usize::from(compute)][usize::from(slot)].built,
            At::Persistent(i) => &self.persistent[&i],
        }
    }

    /// Room for `n` words of lists in `list`'s scratch memory: the chunk
    /// they lie in (its buffer, as a number), their byte offset there and
    /// their CPU address. The chunk's raw view, what a stage reads its
    /// lists through (`t<SLOT_TABLES>`), is made at a single slot of the
    /// list's own when a list first lies in the chunk. None without scratch
    /// memory or a free slot.
    fn place(
        &mut self,
        list: &HostList,
        heap_key: usize,
        host: &crate::descriptor::host::HostHeap,
        n: usize,
        rooted: bool,
    ) -> Option<(usize, u64, *mut u32)> {
        // (The chunk's buffer is lent for this call, not counted: the list
        // holds the chunk until its reset, `HostList::scratch_view`.)
        let place = if rooted {
            list.scratch_view(4 * n as u64).map(|(buffer, offset, _, to)| (buffer, offset, to.cast::<u32>()))
        } else {
            list.scratch_words(n)
        };
        let Some((buffer, offset, to)) = place else {
            once!("draw: dropped, no scratch memory for a stage's table lists");
            return None;
        };
        let chunk = buffer.as_raw() as usize;
        if !self.list_views.contains_key(&(heap_key, chunk)) {
            let view = self.single(heap_key, host)?;
            // SAFETY: a live buffer.
            let width = unsafe { buffer.GetDesc() }.Width;
            self.write_raw_srv(host, view, &buffer, 0, width);
            self.list_views.insert((heap_key, chunk), view);
            // SAFETY: a live buffer.
            self.chunk_gpus.insert(chunk, unsafe { buffer.GetGPUVirtualAddress() });
        }
        Some((chunk, offset, to))
    }

    /// The root constant buffers of `stage`, whose tables' lists `starts` places: the lists
    /// themselves, and the constants its words name (into `Scratch::roots`), with the rows those
    /// begin at ([`State::constant_rows`]). A table the title did not set reads as a list of null
    /// slots, a view that is no constant one as zeros. `words`: the stage's own lists.
    fn root_lists(
        &mut self,
        list: &HostList,
        stage: &crate::pipeline::host::Stage,
        host: &crate::descriptor::host::HostHeap,
        compute: bool,
        starts: &[Placed],
        words: &[u32],
    ) -> Option<()> {
        let mut roots = std::mem::take(&mut self.scratch.roots);
        roots.clear();
        let mut rows = 0;
        let (zeros, nulls) = root_fills(host.title_null())?;
        for &(slot, param) in &stage.table_lists {
            let at = starts.iter().find(|p| p.slot == slot && p.len != 0).and_then(|p| Some(self.chunk_gpus.get(&p.chunk)? + p.offset));
            roots.push((param, at.unwrap_or(nulls)));
        }
        for &(of, param) in &stage.root_constants {
            let word = starts.iter().find(|p| p.slot == of.table).and_then(|p| {
                let list = match p.source {
                    Source::Table(at) => &self.built_ref(compute, at).words,
                    Source::Own(start) => &words[start..start + p.len],
                };
                list.get(usize::from(of.entry)).copied()
            });
            let place = match word {
                None => None,
                Some(w) if w & leonida_shader::emit::CONSTANTS_IN_HEAP != 0 => crate::heapfeed::card_place().map(|(gpu, len)| {
                    let offset = u64::from(w & !leonida_shader::emit::CONSTANTS_IN_HEAP) * 16;
                    // (Those of the title's pool that end before the reads do are elsewhere already:
                    // [`constend`].)
                    (gpu + offset, len.saturating_sub(offset), u64::MAX)
                }),
                Some(w) => self.constant_places.get(&w).copied(),
            };
            // A view of them would end; a root view does not.
            let place = match place {
                Some((_, _, shown)) if shown < u64::from(of.end) => self
                    .past_the_view(list, compute, (of.table, of.entry), (shown, of.end), &stage.shader.hash)
                    .map(|gpu| (gpu, u64::from(of.end), u64::MAX))
                    .or(place),
                place => place,
            };
            let (mut gpu, mut row) = place.and_then(|(gpu, room, _)| root_constants_at(gpu, room, of.end)).unwrap_or((zeros, 0));
            // Rows named in the code: a copy on 256 bytes, as a replacement's constants get.
            if of.named && row != 0 {
                gpu = self.view_constants(list, compute, of.table, u32::from(of.entry), Some(of.end)).unwrap_or(zeros);
                row = 0;
            }
            roots.push((param, gpu));
            rows |= row << (4 * u32::from(of.reg));
        }
        self.constant_rows = rows;
        self.scratch.roots = roots;
        Some(())
    }

    /// `words` written into `list`'s scratch memory ([`State::place`]), in the form `plain`
    /// says ([`write_words`]): their chunk and byte offset.
    fn put(
        &mut self,
        list: &HostList,
        heap_key: usize,
        host: &crate::descriptor::host::HostHeap,
        words: &[u32],
        rooted: bool,
        plain: bool,
    ) -> Option<(usize, u64)> {
        let (chunk, offset, to) = self.place(list, heap_key, host, words.len(), rooted)?;
        // SAFETY: room for these words of the list's scratch memory, which
        // nothing else writes.
        unsafe { write_words(host, words, to, plain) };
        if !plain && shiftcheck::on() {
            self.shifts_written.wrote(host, words);
        }
        Some((chunk, offset))
    }

    /// The word a table's list holds for the record at `from`, an entry
    /// its layout names as `kind`: the host view slot of its staged view; a
    /// single slot of the list's own for a view not staged here; the null
    /// slot for no view. For a constant view, where its constants lie: their
    /// offset in the heap view, or a single slot of the list's own made a
    /// raw view of them ([`table_constants`]). `read`: the binding stage
    /// reads the entry, and the view's memory is made readable for `kind`.
    /// The entry says whether that work is owed at its next read by a
    /// stage: unless the list's bits say its staged slot is ready
    /// ([`Seen`]), or `readable` gave a steady answer for a view at a slot
    /// of the list's own; and how long the work done stands ([`Lasts`]). A
    /// constant view's place owes nothing while the list stands: its bytes
    /// were asked for when it was made. None if a single slot is needed and
    /// none is free. `title`: the index of the record's descriptor in its
    /// heap, none past the heap's end (the caller's [`entries_in`]).
    ///
    /// `kept`: at a walk again of a list, the entry's word as built when it
    /// is the list's own ([`Own`]): taken again where the record still asks
    /// for that kind of word, with its view's memory made readable again and
    /// nothing made.
    ///
    /// A staged slot the list named already whose view the list made
    /// readable with nothing left to do ([`Seen`]) is named with no more
    /// work: its record's slot is found with one load
    /// (`crate::descriptor::stage::quick`). Otherwise the view is taken
    /// (found, or made now; nothing is held for it, [`State::live`]) and
    /// made readable. `record`: the entry's ([`Slot::staged`]).
    #[allow(clippy::too_many_arguments)]
    fn list_entry(
        &mut self,
        list: &HostList,
        title: Option<u32>,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        staged_here: bool,
        from: Slot,
        record: Option<crate::descriptor::Record>,
        kind: ResourceType,
        read: bool,
        kept: Option<(Own, u32)>,
    ) -> Option<Entry> {
        use crate::descriptor::stage::{self, Found, Got};
        #[cfg(feature = "diagnostics")]
        use crate::descriptor::host::drawstat;
        let count = |_what: usize| {
            #[cfg(feature = "diagnostics")]
            drawstat::add(_what, 1);
        };
        #[cfg(feature = "diagnostics")]
        let (staged_kind, constant_kind, single_kind, null_kind, elsewhere_kind) =
            (drawstat::LIST_STAGED, drawstat::LIST_CONSTANT, drawstat::LIST_SINGLE, drawstat::LIST_NULL, drawstat::LIST_ELSEWHERE);
        #[cfg(feature = "diagnostics")]
        let constant_made_kind = drawstat::CONSTANTS_MADE;
        #[cfg(not(feature = "diagnostics"))]
        let (staged_kind, constant_kind, single_kind, null_kind, elsewhere_kind, constant_made_kind) = (0, 0, 0, 0, 0, 0);
        // The word kept for the entry, if it was of this kind.
        let kept_as = |own: Own| kept.and_then(|(was, word)| (was == own).then_some(word));
        // Diagnostics: an entry the layout names as constants whose record
        // is another view's (the stage reads that view's slot as a raw view
        // of constants).
        let as_constants = || {
            #[cfg(feature = "diagnostics")]
            drawstat::add(drawstat::CONSTANTS_OTHER_RECORD, u64::from(kind == ResourceType::Cbv));
        };
        if title.is_none() {
            count(null_kind);
            return Some(Entry { word: host.title_null(), owed: false, lasts: Lasts::List, own: Own::None });
        }
        // Named by the list already, with nothing left to make readable (or
        // nothing to make readable now: the stage does not read it).
        if staged_here
            && self.staged_memo.enabled()
            && let Some(r) = &record
            && let Some(region) = stage::region()
            && let Some((e, ready)) =
                self.staged_memo.repeat(StagedMemo::key(r), region, &mut self.seen, read, |seen, n, texture| {
                    seen.ready(list, n, kind, texture)
                })
        {
            #[cfg(feature = "diagnostics")]
            {
                self.repeat_checked(list, r, read && !e.texture());
                if let Some(n) = stage::numbered(e.slot) {
                    self.kept_checked(list, r, n, kind, e.texture());
                }
            }
            count_view(Sight::Repeat);
            count(staged_kind);
            as_constants();
            let lasts = ready.unwrap_or(Lasts::Counts);
            return Some(Entry { word: e.slot, owed: ready.is_none(), lasts, own: Own::None });
        }
        if staged_here
            && let Some(r) = &record
            && let Some(q) = stage::quick(r)
            && let Some(n) = stage::numbered(q.index)
            && self.seen.named.test(n)
        {
            let ready = self.seen.ready(list, n, kind, q.texture);
            if ready.is_some() || !read {
                // A diagnostic note prevents made_ready. Do not memoize
                // an unread quick answer that might still carry such a note.
                if !cfg!(feature = "diagnostics") || ready.is_some() {
                    self.staged_memo.insert(StagedMemo::key(r), q.index, q.texture);
                }
                #[cfg(feature = "diagnostics")]
                {
                    self.repeat_checked(list, r, read && !q.texture);
                    self.kept_checked(list, r, n, kind, q.texture);
                }
                count_view(if q.carried { Sight::Carried } else { Sight::Table });
                count_view(Sight::Repeat);
                count(staged_kind);
                as_constants();
                let lasts = ready.unwrap_or(Lasts::Counts);
                return Some(Entry { word: q.index, owed: ready.is_none(), lasts, own: Own::None });
            }
        }
        // What follows a view's slot: its memory made readable if the stage
        // reads the entry.
        let after = |view: &View, staged: Option<&stage::Taken>| {
            if read { readable(list, kind, view, staged) } else { None }
        };
        // A buffer view the stage reads left null: counted by why for the
        // stage's program (`crate::nullviews`).
        #[cfg(feature = "diagnostics")]
        crate::nullviews::clear();
        let null_read = |_view: &View| {
            #[cfg(feature = "diagnostics")]
            if read {
                crate::nullviews::note(crate::nullviews::buffer_why(crate::nullviews::last()), 0, 0, _view);
            }
        };
        let view = match record {
            Some(r) if staged_here => match first_named(&r, &self.live) {
                Got::Staged(taken) => {
                    // What its making noted (a structured view read raw).
                    #[cfg(feature = "diagnostics")]
                    let why = taken.why();
                    #[cfg(not(feature = "diagnostics"))]
                    let why = 0;
                    #[cfg(feature = "diagnostics")]
                    if read {
                        crate::nullviews::note(crate::nullviews::buffer_why(why), 0, 0, taken.view());
                    }
                    let index = taken.index();
                    let n = stage::numbered(index);
                    count_view(match (taken.made, taken.found) {
                        (true, _) => Sight::Made,
                        (false, Found::Table) => Sight::Table,
                        (false, Found::Carried) => Sight::Carried,
                        (false, Found::Fallback) => Sight::Fallback,
                    });
                    match n {
                        Some(n) if self.seen.named.test(n) => count_view(Sight::Repeat),
                        _ => {
                            count_view(Sight::First);
                            if let Some(n) = n {
                                self.seen.named.set(n);
                            }
                        }
                    }
                    let texture = crate::descriptor::host::is_texture_view(taken.view());
                    if n.is_some() && why == 0 {
                        self.staged_memo.insert(StagedMemo::key(&r), index, texture);
                    }
                    // (A view whose making noted something is made
                    // readable at every use: the note is counted so.)
                    if !n.is_some_and(|n| self.seen.ready(list, n, kind, texture).is_some())
                        && let Some(steady) = after(taken.view(), Some(&taken))
                        && let Some(n) = n
                        && why == 0
                    {
                        self.seen.made_ready(list, n, steady);
                    }
                    // Owed at its next read unless the list's bits say the
                    // slot is ready for the kind.
                    let ready = n.and_then(|n| self.seen.ready(list, n, kind, texture));
                    count(staged_kind);
                    as_constants();
                    let lasts = ready.unwrap_or(Lasts::Counts);
                    return Some(Entry { word: index, owed: ready.is_none(), lasts, own: Own::None });
                }
                Got::Direct(view) | Got::Other(view) => Some(view),
                Got::Refused(view) => {
                    null_read(&view);
                    let index = match kept_as(Own::Refused) {
                        Some(index) => index,
                        None => {
                            let index = self.single(heap_key, host)?;
                            host.make_null_for(index, &view);
                            index
                        }
                    };
                    let steady = after(&view, None);
                    count(single_kind);
                    as_constants();
                    return Some(Entry { word: index, owed: steady.is_none(), lasts: lasts_of(steady), own: Own::Refused });
                }
                Got::Gone => None,
            },
            _ => {
                let view = from.view();
                if record.is_some() && view.as_ref().is_some_and(|v| !matches!(v, View::Constant(..))) {
                    count(elsewhere_kind);
                }
                view
            }
        };
        let constants = |word: u32| Some(Entry { word, owed: false, lasts: Lasts::List, own: Own::Place });
        // A constant view's place, kept: its bytes were asked for when it was
        // made.
        if matches!(view, Some(View::Constant(..)))
            && let Some(word) = kept_as(Own::Place)
        {
            count(constant_kind);
            return constants(word);
        }
        match view {
            // The null constant view (no address, or no bytes): the
            // console's view of no bytes reads zeros, so does the raw view
            // the shader reads it through. (A raw view of its scratch would
            // hold no fewer than four bytes, which no fill writes.)
            Some(View::Constant(address, size)) if address == 0 || size == 0 => {
                let index = self.null_constants(heap_key, host)?;
                count(constant_kind);
                #[cfg(feature = "diagnostics")]
                drawstat::add(drawstat::CONSTANTS_NULL, 1);
                constants(index)
            }
            // A constant view: where its constants lie, for the shader's
            // raw loads (`leonida_shader::emit::SLOT_TABLES`).
            Some(View::Constant(address, size)) => match table_constants(list, host, &mut self.memo, &mut self.constants_once, address, size) {
                Some(Constants::InHeap(units)) => {
                    count(constant_kind);
                    // Diagnostics: the bytes kept for the compare once the
                    // list has run (`crate::constcheck`); and an entry the
                    // layout names as another kind of view, which reads the
                    // null slot for this dword.
                    #[cfg(feature = "diagnostics")]
                    {
                        list.heap_constants(address, size, self.pipeline);
                        drawstat::add(drawstat::CONSTANTS_OTHER_KIND, u64::from(kind != ResourceType::Cbv));
                    }
                    self.in_place_bytes = constend::noted(address, size);
                    constants(leonida_shader::emit::CONSTANTS_IN_HEAP | units)
                }
                Some(Constants::At(buffer, offset)) => {
                    // (With the room a constant buffer view of them had:
                    // each source holds them on 256 bytes.)
                    let (index, made) = self.constants_slot(host, heap_key, &buffer, offset, size)?;
                    count(constant_kind);
                    if made {
                        count(constant_made_kind);
                    }
                    constants(index)
                }
                None => {
                    count(null_kind);
                    Some(Entry { word: host.title_null(), owed: false, lasts: Lasts::List, own: Own::None })
                }
            },
            Some(view) => {
                let index = match kept_as(Own::View).filter(|&index| self.single_stands((heap_key, index), &view)) {
                    Some(index) => index,
                    None => {
                        // (Read before the view is made: a change told meanwhile
                        // has it made again at the next walk.)
                        let stamp = stage::seq();
                        let index = self.single(heap_key, host)?;
                        if let Some(resource) = host.make_held(index, &view) {
                            self.held.push(HeldResource(resource));
                        }
                        self.single_stamps.insert((heap_key, index), stamp);
                        index
                    }
                };
                null_read(&view);
                let steady = after(&view, None);
                count(single_kind);
                as_constants();
                Some(Entry { word: index, owed: steady.is_none(), lasts: lasts_of(steady), own: Own::View })
            }
            None => {
                once!("table entry: one its layout names holds no view, it is given the null slot");
                count(null_kind);
                Some(Entry { word: host.title_null(), owed: false, lasts: Lasts::List, own: Own::None })
            }
        }
    }

    /// Whether the view of `view` the list made at its single slot `at` (by
    /// view heap) shows what it names now: no change told since met it
    /// (`stage::changed`). A staged view that a change meets is found gone by
    /// the walk; one of the list's own, no change finds: it went on showing
    /// the texture a streamed one had before its levels changed, beside draws
    /// that show the new one. (`LEONIDA_SINGLE_VIEWS_FRESH`; adapted from a
    /// GPL-3.0 port, see docs/credits.md.)
    fn single_stands(&mut self, at: (usize, u32), view: &View) -> bool {
        if !crate::perf_flags::single_views_fresh() {
            return true;
        }
        let Some(stamp) = self.single_stamps.get_mut(&at) else { return true };
        let now = crate::descriptor::stage::seq();
        if now != *stamp && crate::descriptor::stage::view_met_since(*stamp, view) {
            return false;
        }
        *stamp = now;
        true
    }

    /// The single slot of the list's own that shows the `size` bytes of
    /// constants at `offset` of `buffer`, on 256 bytes with the room to the
    /// next, as the shader reads them: a raw view, and a constant buffer view
    /// in the slot behind it where those are read too. And whether it was
    /// made now (else one of the same bytes found again).
    fn constants_slot(
        &mut self,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        buffer: &ID3D12Resource,
        offset: u64,
        size: u32,
    ) -> Option<(u32, bool)> {
        let len = u64::from(size).next_multiple_of(256);
        let key = (heap_key, buffer.as_raw() as usize, offset, len);
        self.table_raw_slot(key, |state| {
            crate::phasework::count(crate::phasework::Count::ConstantViews, 1);
            let index = state.single(heap_key, host)?;
            state.write_raw_srv(host, index, buffer, offset, len);
            if leonida_shader::emit::root_tables() {
                // SAFETY: a live buffer.
                let (gpu, width) = unsafe { (buffer.GetGPUVirtualAddress(), buffer.GetDesc().Width) };
                state.constant_places.insert(index, (gpu + offset, width.saturating_sub(offset), len));
            }
            if leonida_shader::emit::constants_cbv_views() {
                host.constants_at(index + 1, buffer, offset, size);
            }
            Some(index)
        })
    }

    /// A list's entry for the view whose record is at `handle`, made in a
    /// single slot of the stage's own list, for a stage whose program takes
    /// as a slot alone an entry named by its bytes' place ([`bytes_word`],
    /// `slot_views`); the view's
    /// memory made readable as `kind`, the layout's class of the entry. The
    /// null slot where the record names no view; None if no single slot is
    /// free.
    fn view_entry(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        handle: u64,
        kind: ResourceType,
    ) -> Option<u32> {
        // The entries here are the fed heap's bytes ([`bytes_word`]), whose
        // host buffer is one for the run: the slot a bind of this list made
        // for the same record shows the same bytes, and stays the list's
        // until its submission has run. What the read needs of the list is
        // asked at every bind all the same. Adapted from a GPL-3.0 port
        // (see docs/credits.md).
        let placed = if crate::perf_flags::list_byte_views() { crate::descriptor::placed_words_at(handle) } else { None };
        let (key, view) = match placed {
            Some((words, view)) => {
                if let Some(&index) = self.byte_views.get(&(heap_key, words)) {
                    readable(list, kind, &view, None);
                    crate::counts::add(crate::counts::Of::ByteViewsAgain);
                    return Some(index);
                }
                (Some((heap_key, words)), view)
            }
            None => match crate::descriptor::view(handle) {
                Some(view) => (None, view),
                None => return Some(host.title_null()),
            },
        };
        let index = self.single(heap_key, host)?;
        // (A view the host could not make is tried again at the next bind.)
        if let Some(resource) = host.make_held(index, &view) {
            self.held.push(HeldResource(resource));
            if let Some(key) = key {
                self.byte_views.insert(key, index);
            }
        }
        readable(list, kind, &view, None);
        crate::tablefill::add(crate::tablefill::N::ByteViews, 1);
        Some(index)
    }

    /// A list's entry for `view`, at a place the shader moves halves
    /// through, shown as `twin`, its unsigned twin (`crate::halves`): a
    /// single slot of the stage's own list; the view's memory made readable
    /// as `kind`, the layout's class of the entry. None if no single slot is
    /// free.
    fn twin_entry(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        view: &View,
        twin: &View,
        kind: ResourceType,
    ) -> Option<u32> {
        let index = self.single(heap_key, host)?;
        if let Some(resource) = host.make_held(index, twin) {
            self.held.push(HeldResource(resource));
        }
        readable(list, kind, view, None);
        crate::halves::add(crate::halves::N::Twins, 1);
        Some(index)
    }

    /// Diagnostics builds, at an entry of
    /// record `r` named with no more work as a staged slot: (`refreshed`: a
    /// buffer view made readable) the list has its refresh, or holds its
    /// copy whose card buffer is the layer's; of a buffer object's copy, if
    /// no write lock on an object opened since the bind's count ([`Seen`])
    /// and one on this object is open, the list noted its use under the open
    /// lock (the lock was open at the ask the slot's bit stands on).
    #[cfg(feature = "diagnostics")]
    fn repeat_checked(&self, list: &HostList, r: &crate::descriptor::Record, refreshed: bool) {
        use crate::descriptor::host::drawstat;
        drawstat::add(drawstat::REPEAT_COMPARED, 1);
        let Some(taken) = crate::descriptor::stage::find(r, &self.live) else {
            return;
        };
        let Some(((shadow, address, len), _, _)) = taken.answer().filter(|_| refreshed) else {
            return;
        };
        if !shadow.refresh_asked(list, address, len) {
            repeat_differs("a staged buffer view's refresh or its copy's hold", address, list.refresh_key().1);
        }
        if let Some(object) = shadow.object()
            && object.in_class()
            && self.seen.opened == crate::bufobj::opened()
            && object.lock_open()
            && !list.noted_open_use(object)
        {
            repeat_differs("a buffer object's use under an open write lock", address, self.seen.opened);
        }
    }

    /// Diagnostics builds, at an entry of record `r` skipped as a placed
    /// texture's that is settled for the list ([`Steady::Kept`], slot `n`): a
    /// walk of it now settles it the same way, having done nothing. The walk
    /// counts as one (the read counters of these builds do not show what the
    /// skip saves), and where it does differ it also does the work missed.
    #[cfg(feature = "diagnostics")]
    fn kept_checked(&self, list: &HostList, r: &crate::descriptor::Record, n: usize, kind: ResourceType, texture: bool) {
        use crate::descriptor::host::drawstat;
        if !texture || kind != ResourceType::Srv || !self.seen.kept_texture.test(n) {
            return;
        }
        drawstat::add(drawstat::KEPT_COMPARED, 1);
        let same = crate::descriptor::stage::find(r, &self.live)
            .is_some_and(|taken| matches!(readable(list, kind, taken.view(), Some(&taken)), Some(Steady::Kept)));
        if !same {
            repeat_differs("a placed texture's read", u64::from(r.i), n as u64);
        }
    }

    /// The slot of the list's own, in the view heap `heap_key`, that reads
    /// zeros as a raw view: what a table's null constant view is read
    /// through. Made at the list's first such entry, held with its other
    /// dynamic slots; kept in `list_views` under no chunk.
    fn null_constants(&mut self, heap_key: usize, host: &crate::descriptor::host::HostHeap) -> Option<u32> {
        if let Some(&index) = self.list_views.get(&(heap_key, 0)) {
            return Some(index);
        }
        let index = self.single(heap_key, host)?;
        host.null_raw_at(index);
        if leonida_shader::emit::constants_cbv_views() {
            host.null_constants_at(index + 1);
        }
        self.list_views.insert((heap_key, 0), index);
        Some(index)
    }

    /// A single dynamic slot of the view heap `heap_key`
    /// for this list, taken [`SINGLES_AT_ONCE`] at a time and held with the
    /// list's other dynamic slots until its submission has run.
    ///
    /// Where singles go in pairs (constants read through constant buffer
    /// views too), the slot behind it is made a null constant buffer view
    /// first: the shader reads a table entry the layout names as constants
    /// there, and only a constant view's own arm and [`Self::null_constants`]
    /// write theirs. Any other single (a refused view, another view's record)
    /// so reads zeros there, not what an earlier list left in the slot.
    fn single(&mut self, heap_key: usize, host: &crate::descriptor::host::HostHeap) -> Option<u32> {
        let index = self.take_single(heap_key, host)?;
        if leonida_shader::emit::constants_cbv_views() {
            host.null_constants_at(index + 1);
        }
        Some(index)
    }

    /// The slot [`Self::single`] hands out (it alone calls this): the next of
    /// the list's batch, or the first of a new one.
    fn take_single(&mut self, heap_key: usize, host: &crate::descriptor::host::HostHeap) -> Option<u32> {
        if self.singles.0 != heap_key {
            self.singles = (heap_key, Vec::new());
        }
        if let Some(index) = self.singles.1.pop() {
            return Some(index);
        }
        // (Two slots each where constants are read through constant buffer views
        // too: the second is the constants' there.)
        let each = if leonida_shader::emit::constants_cbv_views() { 2 } else { 1 };
        let (first, n) = match host.dynamic(SINGLES_AT_ONCE) {
            Some(first) => (first, SINGLES_AT_ONCE),
            None => (host.dynamic(each)?, each),
        };
        self.dynamic.push((host.serial, first, n));
        #[cfg(feature = "diagnostics")]
        crate::descriptor::host::drawstat::add(crate::descriptor::host::drawstat::LIST_SINGLES, u64::from(n));
        self.singles.1.extend((first..first + n).step_by(each as usize).skip(1).rev());
        Some(first)
    }

    /// The first draws, at debug level: what they bind and read
    /// (diagnostics builds).
    #[cfg(feature = "diagnostics")]
    fn trace(&self, kind: &str, count: u32, first: u32) {
        static TRACED: AtomicU64 = AtomicU64::new(0);
        if !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        let listed = crate::capture::listed(crate::queue::presented() + 1);
        let logged = listed || TRACED.fetch_add(1, Ordering::Relaxed) < 64;
        let targets: Vec<String> = self
            .targets
            .iter()
            .filter_map(|&t| crate::resource::host_made(t as This))
            .map(|t| {
                // SAFETY: a live resource.
                let d = unsafe { t.GetDesc() };
                format!("{}x{} f{}", d.Width, d.Height, d.Format.0)
            })
            .collect();
        let v = self.vertex[0];
        let line = format!(
            "{kind} {count} from {first} topology {} pipeline {:#x} targets {targets:?} vb {:#x}+{} stride {} reads {:?}",
            self.topology,
            self.pipeline,
            v.address,
            v.size,
            v.stride,
            self.reads(false)
        );
        if logged {
            tracing::debug!("draw {line}");
        }
        let mut frame = FRAME.lock().unwrap_or_else(|e| e.into_inner());
        if frame.len() < 256 {
            frame.push(line);
        }
    }

    /// What a draw's shaders read, one line per used resource (diagnostics
    /// builds).
    #[cfg(feature = "diagnostics")]
    fn reads(&self, compute: bool) -> Vec<String> {
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return vec!["no host pipeline".into()];
        };
        let mut out = Vec::new();
        for stage in &p.stages {
            let t = stage.translated();
            for u in &t.used {
                let what = match (u.root, self.roots_ref(compute).get(usize::from(u.slot))) {
                    (RootType::Table, Some(Root::Table(table))) => {
                        let handle = table + u64::from(u.table_offset_dwords) * 4;
                        describe(crate::descriptor::view(handle).as_ref())
                    }
                    (root, _) => format!("{root:?}"),
                };
                out.push(format!(
                    "{} {:?} s{}+{}: {what}",
                    stage.shader.hash, u.kind, u.slot, u.table_offset_dwords
                ));
            }
        }
        out
    }

    /// With frame generation (`crate::hudless`), before a draw into one
    /// colour target without depth: if the target is one the title
    /// presents, the draw is told there, where the colour without the
    /// interface is copied in front of the title's interface composite.
    /// `triangle`: one triangle, one instance (the composite's shape).
    /// Only copies and barriers are recorded; the target is moved back to
    /// a render target by the draw's own preparation.
    fn before_shown_target(&self, list: &HostList, triangle: bool) {
        if self.depth != 0 {
            return;
        }
        let &[target] = self.targets.as_slice() else {
            return;
        };
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return;
        };
        if p.compute || p.mesh {
            return;
        }
        crate::hudless::before_target_draw(list, target as This, p, triangle);
    }

    pub(crate) fn draw(
        &mut self,
        list: &HostList,
        vertices: u32,
        instances: u32,
        first: u32,
        first_instance: u32,
    ) {
        if self.into_a_lamps_map(list) || self.masked_out(list) {
            return;
        }
        #[cfg(feature = "diagnostics")]
        self.trace("draw", vertices, first);
        if crate::hudless::wanted() {
            self.before_shown_target(list, vertices == 3 && instances == 1);
        }
        // Begin first-use coverage before `prepare` resolves the bound
        // views; a skipped draw still ends false below.
        #[cfg(feature = "diagnostics")]
        list.first_use_begin();
        let ready = self.prepare(list, false);
        // A pipeline with the rectangle geometry stage draws the title's
        // vertices as they are; any other gets its rectangles expanded.
        let rects = self.topology == RECTANGLES && !self.completes_rects();
        let ran = ready && (!rects || self.rectangles(list, vertices, first));
        if rects {
            // (the expansion set vertex buffers of its own on the host list)
            self.input_vertex = None;
        }
        if ran {
            // Rectangles were expanded into their own vertex buffers.
            let (count, from) = if rects {
                (vertices / 3 * 6, 0)
            } else {
                (vertices, first)
            };
            #[cfg(feature = "diagnostics")]
            list.note_op(|| self.op_text(format!("draw {count}x{instances}"), false));
            #[cfg(not(feature = "diagnostics"))]
            list.note_program(|| self.program_text("draw"));
            #[cfg(feature = "diagnostics")]
            self.draw_bytes(list, None);
            #[cfg(feature = "diagnostics")]
            let cells = self.cells_before(list);
            #[cfg(feature = "diagnostics")]
            let recorded =
                self.record_before(list, false, || format!("draw {count}x{instances} from {from} instance {first_instance}"));
            let hud = self.hud_viewport();
            let frontend = hud.or_else(|| if count == 3 && instances == 1 { self.native_frontend_viewport() } else { None });
            if let Some(viewport) = hud { self.set_hud_scissors(list, viewport); }
            if let Some(viewport) = frontend {
                viewports(list, &[viewport]);
            }
            let card = crate::phasework::enter(crate::phasework::Kind::CardDraw);
            let held = list.list.twins_held();
            // SAFETY: an open list with everything set.
            unsafe {
                list.list
                    .DrawInstanced(count, instances, from, first_instance)
            };
            // (`crate::barriers::twins`: the title's draws write no texture its barriers left for reads)
            if held {
                list.list.twins_held_on();
            }
            drop(card);
            if hud.is_some() { scissors(list, &self.scissors); }
            if frontend.is_some() {
                viewports(list, &self.viewports);
            }
            #[cfg(feature = "diagnostics")]
            crate::passrec::after(list, recorded);
            #[cfg(feature = "diagnostics")]
            self.cells_after(list, cells);
            #[cfg(feature = "diagnostics")]
            self.note_views(list, false, None);
            crate::counts::add(crate::counts::Of::Drawn);
        }
        #[cfg(feature = "diagnostics")]
        list.first_use_end(ran && vertices != 0 && instances != 0 && (!rects || vertices >= 3));
        self.queried(list, ran);
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            count_listed(self.pipeline as This);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }

    /// A title draw on `list`, recorded on the host if `ran`: the title's
    /// occlusion queries open there note it (`crate::query::drawn`), with
    /// the host pipeline's depth, stencil and blend state and the targets
    /// it drew into (diagnostics).
    pub(crate) fn queried(&self, list: &HostList, ran: bool) {
        if !list.queries().open() {
            return;
        }
        crate::query::drawn(list, ran, || match crate::pipeline::host_pipeline(self.pipeline as This) {
            Some(p) if ran => format!(
                "{}; {} colour targets, depth target {}",
                if p.state.is_empty() { "no state" } else { &p.state },
                self.targets.len(),
                self.depth != 0
            ),
            _ => "not drawn".to_owned(),
        });
    }

    /// Whether the bound pipeline completes rectangles itself, in the
    /// geometry stage rectangle pipelines get (`HostPipeline::rects`).
    fn completes_rects(&self) -> bool {
        // As the draw asks for it (an indexed draw asks here first): in play, not waited for where the draw
        // may go without it.
        self.draw_pipeline().is_some_and(|p| p.rects)
    }

    /// Draw the legacy frontend projection on its authored canvas (Darner / DexNom).
    fn set_hud_scissors(&mut self, list: &HostList, viewport: D3D12_VIEWPORT) {
        map_hud_scissors_into(&mut self.hud_scissors, &self.scissors, viewport);
        scissors(list, &self.hud_scissors);
    }

    fn hud_viewport(&mut self) -> Option<D3D12_VIEWPORT> {
        if !crate::hud_layout::active() {
            return None;
        }
        let &[target] = self.targets.as_slice() else { return None };
        let resource = crate::resource::host_copy_made(target as This)?;
        // SAFETY: the shared host copy remains live for this query.
        let desc = unsafe { resource.texture.GetDesc() };
        let [viewport] = self.viewports.as_slice() else { return None };
        if (desc.Width, desc.Height, desc.Format.0) != (3840, 2160, 28)
            || (viewport.TopLeftX, viewport.TopLeftY, viewport.Width, viewport.Height) != (0.0, 0.0, 3840.0, 2160.0)
        {
            return None;
        }
        let pipeline = crate::pipeline::host_pipeline(self.pipeline as This)?;
        // A stencil quad begins the radar background group. Identify its
        // geometry as well as its shader, since menus use the same shader.
        if pipeline.stages.iter().any(|s| s.shader.hash == "2372f66e8b65736f") {
            self.hud_radar_group = (|| {
                let Root::Table(table) = self.roots_ref(false).first()? else { return None };
                let View::Constant(address, 768) = crate::descriptor::view(*table)? else { return None };
                let mut bytes = [0u8; 16];
                if !crate::host::read_into(address as *const u8, &mut bytes) { return None; }
                let x = f32::from_le_bytes(bytes[..4].try_into().ok()?);
                let translation = f32::from_le_bytes(bytes[12..].try_into().ok()?);
                Some((x - 0.3229167).abs() < 0.0001 && (translation + 0.97083336).abs() < 0.0001)
            })().is_some_and(|matched| matched) as u8;
        }
        let minimap = (|| {
            if !pipeline.stages.iter().any(|s| s.shader.hash == "67e814f3c3be6dac")
                || !pipeline.stages.iter().any(|s| s.shader.hash == "46447d58f4954cd1")
            {
                return None;
            }
            let Root::Table(table) = self.roots_ref(false).first()? else { return None };
            let View::Shader(source, _) = crate::descriptor::view(*table)? else { return None };
            let source = crate::resource::host_copy_made(source as This)?;
            // SAFETY: the shared host copy remains live for this query.
            let source = unsafe { source.texture.GetDesc() };
            // The isolated radar surface observed in the retail Series X capture.
            Some((source.Width, source.Height, source.Format.0) == (994, 624, 87))
        })().unwrap_or(false);
        let radar_group = self.hud_radar_group != 0;
        if minimap {
            // The adjacent clock and mouse glyph are submitted after the
            // radar texture, until the next stencil group starts.
            self.hud_radar_group = 2;
        }
        crate::hud_layout::viewport(*viewport, minimap || radar_group)
    }

    fn native_frontend_viewport(&self) -> Option<D3D12_VIEWPORT> {
        let &(width, height) = leonida_core::NATIVE_OUTPUT.get()?;
        if self.depth != 0 {
            return None;
        }
        let [viewport] = self.viewports.as_slice() else {
            return None;
        };
        if (viewport.TopLeftX, viewport.TopLeftY, viewport.Width, viewport.Height) != (0.0, 0.0, width as f32, height as f32) {
            return None;
        }
        let pipeline = crate::pipeline::host_pipeline(self.pipeline as This)?;
        if !pipeline.stages.iter().any(|stage| stage.shader.hash == "0602c2384acbb3b2")
            || !pipeline.stages.iter().any(|stage| stage.shader.hash == "a78d088fa55aa495")
        {
            return None;
        }
        let Root::Table(table) = self.roots_ref(false).first()? else {
            return None;
        };
        let View::Constant(address, 480) = crate::descriptor::view(table.checked_add(64)?)? else {
            return None;
        };
        let mut matrix = [0u8; 64];
        if !crate::host::read_into(address.checked_add(64)? as *const u8, &mut matrix) {
            return None;
        }
        #[rustfmt::skip]
        let legacy_projection: [f32; 16] = [
            2.0 / 3840.0, 0.0, 0.0, 0.0,
            0.0, -2.0 / 2160.0, 0.0, 0.0,
            0.0, 0.0, -1.0, 0.0,
            -1.0, 1.0, 0.0, 1.0,
        ];
        if !matrix.as_chunks::<4>().0.iter().zip(legacy_projection).all(|(word, expected)| f32::from_le_bytes(*word) == expected)
        {
            return None;
        }
        static FIRST: std::sync::Once = std::sync::Once::new();
        FIRST.call_once(|| tracing::info!("the frontend's legacy 4K projection drawn on the 1440p target"));
        Some(D3D12_VIEWPORT { Width: 3840.0, Height: 2160.0, ..*viewport })
    }

    /// Binds vertex buffers holding the rectangles of vertices `first..first
    /// + count` as triangles, made when the list is submitted.
    fn rectangles(&self, list: &HostList, count: u32, first: u32) -> bool {
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return false;
        };
        let rects = u64::from(count / 3);
        for slot in 0..32 {
            let elements: Vec<(u32, u32)> = p
                .inputs
                .iter()
                .filter(|e| e.slot == slot && !e.per_instance)
                .map(|e| (e.offset, e.format))
                .collect();
            if elements.is_empty() {
                continue;
            }
            let v = self.vertex[slot as usize];
            let stride = u64::from(v.stride);
            let from = v.address + u64::from(first) * stride;
            // A product that overflows u64 is refused, not wrapped: a
            // wrapped size would hand the GPU a tiny buffer for a huge
            // draw.
            let (Some(vertex_len), Some(scratch_len)) = (
                rects_scratch_len(rects, 3, stride),
                rects_scratch_len(rects, 6, stride),
            ) else {
                once!(slot, "rectangles: scratch size overflows, not drawn");
                return false;
            };
            // The view's `SizeInBytes` is u32: a scratch that does not fit
            // in u32 would truncate there, so the view would not describe
            // the bytes the CPU filled. Refused before any allocation.
            if scratch_len > u64::from(u32::MAX) {
                once!(slot, "rectangles: scratch size exceeds u32, not drawn");
                return false;
            }
            if v.address == 0
                || stride == 0
                || !vertices_fit(first, count, stride, u64::from(v.size))
                || crate::shadow::find(from, vertex_len).is_none()
            {
                once!(slot, "rectangles: vertices outside their buffer, not drawn");
                return false;
            }
            // Vertices in memory the GPU owns: title memory there holds
            // nothing (said once, counted).
            if crate::regions::touches_owned(from as usize, vertex_len as usize) {
                crate::regions::refused(crate::regions::Refused::Rects, from as usize, vertex_len as usize);
                return false;
            }
            let Some((gpu, to)) = list.scratch(scratch_len) else {
                return false;
            };
            // A piece's address is not memory: its system copy is read
            // (`crate::pieces`).
            let address = from;
            let from = crate::pieces::readable(from, vertex_len, crate::pieces::Reader::Rects);
            // No live piece behind a piece's address: nothing to read.
            if crate::pieces::holds(from, 1) {
                once!(slot, "rectangles: vertices at a piece's address with no piece, not drawn");
                return false;
            }
            // A piece's system copy lies in the streaming allocator's arena,
            // whose blocks' pages are decommitted at their release
            // (`crate::pager`), which nothing orders with the submission
            // that reads them.
            let system_copy = from != address;
            let (from, to, stride) = (from as usize, to as usize, stride as usize);
            let n = rects as usize;
            list.defer_host_read(from as *const u8, n * 3 * stride, move || {
                // The vertices are read in place, at submission: no change
                // of mapping under the read (see
                // `crate::watch::title_memory_reading`).
                let _mapped = crate::watch::title_memory_reading(from, n * 3 * stride);
                // SAFETY: the scratch memory is the list's.
                let dst = unsafe { std::slice::from_raw_parts_mut(to as *mut u8, n * 6 * stride) };
                if system_copy {
                    // A piece's system copy may be gone by now: copied with
                    // a read that fails instead of faulting. Gone, the
                    // vertices are zeros: every vertex the same, triangles
                    // of no area, nothing drawn (but by a vertex shader
                    // that places vertices by `SV_VertexID`).
                    let mut src = vec![0u8; n * 3 * stride];
                    if crate::safecopy::copy_known(from as *const u8, src.as_mut_ptr(), src.len()) {
                        crate::primitive::expand_rects(&src, dst, stride, &elements);
                    } else {
                        dst.fill(0);
                        crate::pieces::rects_gone();
                    }
                    return;
                }
                // SAFETY: the vertices lie in a title buffer (checked when
                // recorded).
                let src = unsafe { std::slice::from_raw_parts(from as *const u8, n * 3 * stride) };
                crate::primitive::expand_rects(src, dst, stride, &elements);
            });
            let view = D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: gpu,
                SizeInBytes: scratch_len as u32,
                StrideInBytes: v.stride,
            };
            // SAFETY: an open list; the view names live scratch memory.
            unsafe { list.list.IASetVertexBuffers(slot, Some(&[view])) };
        }
        true
    }

    pub(crate) fn draw_indexed(
        &mut self,
        list: &HostList,
        indices: u32,
        instances: u32,
        first: u32,
        base: i32,
        first_instance: u32,
    ) {
        if self.into_a_lamps_map(list) || self.masked_out(list) {
            return;
        }
        #[cfg(feature = "diagnostics")]
        self.trace("indexed", indices, first);
        // Indexed rectangles are drawn by the rectangle geometry stage
        // alone (nothing expands them on the CPU).
        let lost = self.topology == RECTANGLES && !self.completes_rects();
        if lost {
            once!("rectangles: indexed ones not drawn");
        }
        if crate::hudless::wanted() {
            self.before_shown_target(list, false);
        }
        // Begin first-use coverage before `prepare` resolves the bound
        // views; a lost indexed rectangle still ends false below.
        #[cfg(feature = "diagnostics")]
        list.first_use_begin();
        let ran = !lost && self.prepare(list, true);
        if ran {
            #[cfg(feature = "diagnostics")]
            list.note_op(|| self.op_text(format!("indexed {indices}x{instances}"), false));
            #[cfg(not(feature = "diagnostics"))]
            list.note_program(|| self.program_text("indexed"));
            #[cfg(feature = "diagnostics")]
            self.draw_bytes(list, None);
            #[cfg(feature = "diagnostics")]
            let cells = self.cells_before(list);
            #[cfg(feature = "diagnostics")]
            let recorded = self.record_before(list, false, || {
                format!("indexed {indices}x{instances} from {first} base {base} instance {first_instance}")
            });
            let hud = self.hud_viewport();
            if let Some(viewport) = hud {
                self.set_hud_scissors(list, viewport);
                viewports(list, &[viewport]);
            }
            let card = crate::phasework::enter(crate::phasework::Kind::CardDraw);
            let held = list.list.twins_held();
            // SAFETY: an open list with everything set.
            unsafe {
                list.list
                    .DrawIndexedInstanced(indices, instances, first, base, first_instance)
            };
            // (`crate::barriers::twins`: the title's draws write no texture its barriers left for reads)
            if held {
                list.list.twins_held_on();
            }
            drop(card);
            if hud.is_some() {
                scissors(list, &self.scissors);
                viewports(list, &self.viewports);
            }
            #[cfg(feature = "diagnostics")]
            crate::passrec::after(list, recorded);
            #[cfg(feature = "diagnostics")]
            self.cells_after(list, cells);
            #[cfg(feature = "diagnostics")]
            self.note_views(list, false, None);
            crate::counts::add(crate::counts::Of::Drawn);
        }
        #[cfg(feature = "diagnostics")]
        list.first_use_end(ran && indices != 0 && instances != 0);
        self.queried(list, ran);
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            count_listed(self.pipeline as This);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }
}

impl State {
    /// Indirect execution of a one-argument signature of `kind` (PC
    /// numbering: 0 draw, 1 indexed draw, 2 dispatch, 10 mesh dispatch) with
    /// records `stride` bytes apart at title address `arguments`, and the
    /// record count at `count` if the title gives one: the GPU reads them
    /// from the buffer's host copy, where earlier dispatches may have
    /// written them. False if it cannot run on the host.
    pub(crate) fn execute_indirect(
        &mut self,
        list: &HostList,
        (kind, stride, max): (u32, u32, u32),
        arguments: u64,
        count: Option<u64>,
    ) -> bool {
        const DRAW: u32 = 0;
        const INDEXED: u32 = 1;
        const DISPATCH: u32 = 2;
        const MESH: u32 = 10;
        // Skip before the argument clamp can mutate the indirect buffer.
        if crate::pipeline::is_skipped(self.pipeline as This) {
            if kind == DISPATCH {
                crate::pipeline::note_unwritten(self.pipeline as This);
            }
            #[cfg(feature = "diagnostics")]
            crate::pipeline::note_drop(self.pipeline as This);
            return false;
        }
        if crate::pipeline::is_builder(self.pipeline as This) {
            return false;
        }
        // (done: nothing of it exists)
        if kind != DISPATCH && (self.into_a_lamps_map(list) || self.masked_out(list)) {
            return true;
        }
        #[cfg(feature = "diagnostics")]
        let why = |what: &str| crate::pipeline::note_why(format!("indirect kind {kind}: {what}"));
        #[cfg(not(feature = "diagnostics"))]
        let why = |_: &str| {};
        // A draw (not a dispatch) may go without its pipeline being made in play, as a direct one does
        // (`draw_pipeline`); `masked_out` above asked as it does.
        let p = if kind == DISPATCH {
            host_or_listed(self.pipeline as This)
        } else {
            let p = self.draw_pipeline();
            if p.is_none() {
                count_listed(self.pipeline as This);
            }
            p
        };
        let Some(p) = p else {
            if kind == DISPATCH {
                crate::pipeline::note_unwritten(self.pipeline as This);
            }
            #[cfg(feature = "diagnostics")]
            crate::pipeline::note_drop(self.pipeline as This);
            return false;
        };
        // Indirect rectangles (the title's tiled lighting, 256
        // indirect draws a frame, makes their corners from the vertex
        // number) are completed by the pipeline's geometry stage: the
        // arguments stay the title's, three vertices a rectangle. They
        // cannot be expanded on the CPU, which does not know their count.
        // shortcut: in a pipeline without that stage, a rectangle with no
        // per-vertex inputs is drawn as its first triangle (three vertices,
        // half of it), and one with vertex buffers is not drawn.
        let made_rects = !p.rects
            && kind == DRAW
            && self.topology == RECTANGLES
            && !p.inputs.iter().any(|e| !e.per_instance);
        if made_rects {
            once!("rectangles: indirect ones without vertex inputs drawn as their first triangle");
        }
        let matches_kind = match kind {
            DRAW | INDEXED => {
                (self.topology != RECTANGLES || made_rects || p.rects) && !p.compute && !p.mesh
            }
            MESH => !p.compute && p.mesh,
            DISPATCH => p.compute,
            _ => false,
        };
        if !matches_kind {
            why(&format!(
                "pipeline mismatch (compute {}, mesh {}, topology {})",
                p.compute, p.mesh, self.topology
            ));
            return false;
        }
        if let Some(views_at) = p.hair_views {
            self.note_hair_tables(views_at);
        }
        // (Ahead of all that is bound or bounded for it.)
        if p.glass_rays {
            self.one_picture_in_double_glass(list);
        }
        let len = u64::from(stride) * u64::from(max.max(1));
        // (Found again, in the memo, where they are asked for below: what it
        // lends does not outlast its next find.)
        const ARGUMENTS: &str = "arguments outside title buffers";
        const COUNT: &str = "count outside title buffers";
        if self.memo.find(arguments, len, Asker::Indirect).is_none() {
            why(ARGUMENTS);
            if kind == DISPATCH {
                crate::pipeline::note_unwritten(self.pipeline as This);
            }
            return false;
        }
        if let Some(at) = count
            && self.memo.find(at, 4, Asker::Indirect).is_none()
        {
            why(COUNT);
            if kind == DISPATCH {
                crate::pipeline::note_unwritten(self.pipeline as This);
            }
            return false;
        }
        let Some(signature) = matches!(kind, DRAW | INDEXED | DISPATCH | MESH)
            .then(|| host_signature(kind, stride))
            .flatten()
        else {
            why("no host signature");
            return false;
        };
        // One dispatch, which may ask for more groups than Direct3D 12 allows in
        // one dimension: in parts if its program takes the number of its first
        // group, its record can pass that and the card would cut it
        // (`crate::indirect::parts_of`), else as the title made it.
        let program = p.stages.first().map(|stage| stage.shader.hash.as_str());
        let program = program.filter(|_| kind == DISPATCH && max == 1 && count.is_none());
        let based = program.and_then(|_| group_base(p));
        let split = program.filter(|_| based.is_some()).map_or(1, crate::indirect::parts_of);
        let parts = based
            .filter(|_| split > 1)
            .zip(host_signature(DISPATCH, crate::indirect::PART_BYTES as u32));
        // (Held to the clamp's limits: `crate::indirect::capped`.)
        let capped = p.capped && program.is_some();
        // (Its clamped record is alone in its place: the title's stride may be longer.)
        let signature = if capped { host_signature(DISPATCH, crate::indirect::PART_BYTES as u32).unwrap_or(signature) } else { signature };
        #[cfg(feature = "diagnostics")]
        let exempt = based.and(program).filter(|_| parts.is_none() && !capped).map(crate::indirect::bound_of);
        // (Ahead of the refresh and of the fetch.)
        if kind == DISPATCH {
            self.far_windows_wait = 0;
        } else if p.far_windows && crate::barriers::far_windows_wait() {
            // One wait orders every draw behind it: the next ones of this host list need none until a dispatch
            // could have written what they read.
            if crate::barriers::far_windows_wait_due(&mut self.far_windows_wait, list.id()) {
                crate::barriers::wait(list, crate::barriers::Wait::FarWindows);
            }
        }
        // (`_own`: a scratch buffer the list may put another in place of meanwhile.)
        let (bounded, at, counter, _own) = {
            let Some(args) = self.memo.find(arguments, len, Asker::Indirect) else {
                why(ARGUMENTS);
                return false;
            };
            args.refresh(list, arguments, len, Ask::sized(Who::Indirect, len));
            let (buffer, offset) = (HeldByList::new(&args.buffer), args.offset(arguments));
            #[cfg(feature = "diagnostics")]
            let copy = format!("copy {} {}", args.id(), args.placement());
            let counter = match count {
                None => None,
                Some(at) => {
                    let Some(s) = self.memo.find(at, 4, Asker::Indirect) else {
                        why(COUNT);
                        return false;
                    };
                    s.refresh(list, at, 4, Ask::sized(Who::Indirect, 4));
                    Some((HeldByList::new(&s.buffer), s.offset(at)))
                }
            };
            // The title's own record is executed where it is, in its host
            // copy: an indirect execution as the title made it. By the
            // title's ordering a record holds what its writer put there when
            // it is executed (its barrier to execute-indirect after the
            // write, passed through, or its wait for the writer's value: a
            // barrier at the start of the host list after it, `crate::list`
            // `cut`), and the title bounds nothing itself;
            // a clamp pass per such
            // record changed the counts of none. The list's budget does not
            // apply to it. Records executed in parts are clamped: a clamp
            // binds a compute pipeline of its own and copies clamped active
            // records into a place of a scratch buffer.
            // So is any record while a dispatch waits for its program or went without
            // (`crate::unwritten`): no writer stands behind it then.
            let numbers = if parts.is_none() && !capped && max != 0 {
                crate::unwritten::numbers()
            } else {
                crate::unwritten::Numbers::Written
            };
            let mut unclamped = parts.is_none() && !capped;
            // (One in some two hundred: how many groups it asks for, for the log.)
            let looked = program.is_some_and(|program| {
                let parts = if parts.is_some() { split } else { 1 };
                crate::indirect::watch::look(list, (&buffer, offset), program, parts)
            });
            // (It bound its own compute pipeline and root.)
            if looked {
                self.host_pipeline = 0;
                self.host_roots[1] = 0;
            }
            let bounded = if parts.is_some() {
                crate::indirect::bound_split(list, (&buffer, offset)).map(|(own, at)| (HeldByList::new(&own), at, Some(own)))
            } else if capped {
                crate::indirect::bound_capped(list, (&buffer, offset)).map(|(own, at)| (HeldByList::new(&own), at, Some(own)))
            } else if numbers != crate::unwritten::Numbers::Written {
                let count = counter.as_ref().map(|(buffer, at)| (&**buffer, *at));
                match crate::indirect::bound_call(list, (kind, stride, max), (&buffer, offset), count) {
                    Some((own, at)) => {
                        unclamped = false;
                        Some((HeldByList::new(&own), at, Some(own)))
                    }
                    None => Some((buffer, offset, None)).filter(|_| numbers == crate::unwritten::Numbers::Waited),
                }
            } else if kind == MESH && crate::indirect::mesh_records_bound() {
                let counted = counter.as_ref().map(|(buffer, at)| (&**buffer, *at));
                let held = crate::indirect::bound_mesh(list, (&buffer, offset), counted, (stride, max));
                // (The clamp bound its own compute pipeline and root.)
                self.host_pipeline = 0;
                self.host_roots[1] = 0;
                unclamped = held.is_none();
                Some(held.map_or((buffer, offset, None), |(own, at)| (HeldByList::new(&own), at, Some(own))))
            } else {
                Some((buffer, offset, None))
            };
            let Some((bounded, at, own)) = bounded else {
                why("not bounded (no clamp, or arguments not 4-byte aligned)");
                if kind == DISPATCH {
                    crate::pipeline::note_unwritten(self.pipeline as This);
                }
                return false;
            };
            #[cfg(feature = "diagnostics")]
            note_based(exempt, parts.is_some().then_some(p));
            // Diagnostics: whether a record executed as made by its count's
            // bound asks more than the host runs.
            #[cfg(feature = "diagnostics")]
            let checked = exempt.is_some() && {
                let tag = p.stages.first().and_then(|s| u32::from_str_radix(s.shader.hash.get(..8)?, 16).ok());
                crate::indirect::record_check(list, (&*bounded, at), tag.unwrap_or(u32::MAX))
            };
            #[cfg(not(feature = "diagnostics"))]
            let checked = false;
            // (A clamp or a check bound its own compute pipeline and root.)
            if !unclamped || checked {
                self.host_pipeline = 0;
                self.host_roots[1] = 0;
            }
            // Where the record is in what the execution reads: in the
            // scratch buffer, or in the host copy itself.
            #[cfg(feature = "diagnostics")]
            let own = (own, copy, unclamped);
            (bounded, at, counter, own)
        };
        #[cfg(feature = "diagnostics")]
        let (_own, copy, unclamped) = _own;
        // (Alone for a lost card's report, `crate::meshfence`.)
        let turn = if kind == MESH {
            crate::meshfence::turn(list, || crate::pipeline::hashes(self.pipeline as This))
        } else {
            crate::meshfence::Turn::Free
        };
        if turn != crate::meshfence::Turn::Free {
            crate::meshfence::barrier(list);
        }
        let ran = match kind {
            DRAW | INDEXED => self.prepare(list, kind == INDEXED),
            MESH => self.prepare_for(list, false, true),
            // (a helper pass of a shadow chain that goes raw is left out: `crate::raw_shadows`)
            DISPATCH if crate::raw_shadows::armed() && self.raw_chains.skip_pipeline(p) => return true,
            DISPATCH if self.fills_a_lamps_map(p) => return true,
            DISPATCH => self.bind(list, p, true),
            _ => false,
        };
        if self.alone.asks() {
            return false;
        }
        if !ran {
            why("prepare failed");
            if kind == DISPATCH {
                self.note_unbound();
            }
            return false;
        }
        if kind == DISPATCH && crate::rr::hit::armed() && !crate::rr::raw::live() {
            self.observe_rr_hit(list, p);
        }
        if kind == DISPATCH && crate::rr::water::armed() {
            self.observe_rr_water(list, p);
        }
        #[cfg(feature = "diagnostics")]
        list.note_op(|| {
            self.op_text(format!("indirect kind {kind} max {max} at {arguments:#x}"), kind == DISPATCH)
        });
        #[cfg(not(feature = "diagnostics"))]
        list.note_program(|| self.program_text("indirect"));
        #[cfg(feature = "diagnostics")]
        self.draw_bytes(
            list,
            Some(crate::capture::ByteView {
                label: "indirect arguments".to_owned(),
                address: arguments,
                len,
                note: format!("kind {kind}, {max} record(s) of {stride} bytes, as the execution reads them"),
                host: if !unclamped {
                    Err("clamped into the scratch buffer: not read".to_owned())
                } else {
                    Ok((ID3D12Resource::clone(&bounded), at, copy, len))
                },
            }),
        );
        #[cfg(feature = "diagnostics")]
        let cells = if kind == DISPATCH { None } else { self.cells_before(list) };
        #[cfg(feature = "diagnostics")]
        let recorded = self.record_before(list, kind == DISPATCH, || {
            format!("indirect kind {kind} max {max} stride {stride} at {arguments:#x}{}", if parts.is_some() { " in parts" } else { "" })
        });
        // (`crate::rt::gathers`: on AMD cards, a full barrier on both sides of two ray traced gathers)
        let apart = kind == DISPATCH && crate::rt::gathers::before(list, p);
        let card = crate::phasework::enter(crate::phasework::Kind::CardDraw);
        let held = list.list.twins_held();
        // SAFETY: an open list with everything set; the scratch buffer and
        // host copies are kept alive by the list, and the signature is cached.
        unsafe {
            if let Some(((param, dword), signature)) = &parts {
                for part in 0..split {
                    list.list.SetComputeRoot32BitConstant(*param, part * crate::indirect::PART, *dword);
                    let at = at + u64::from(part) * crate::indirect::PART_BYTES;
                    list.list.ExecuteIndirect(*signature, 1, &*bounded, at, None, 0);
                }
                list.list.SetComputeRoot32BitConstant(*param, 0, *dword);
                self.sent.forget(true, *param);
            } else {
                if kind == MESH {
                    list.list.before_mesh_indirect();
                }
                list.list.weighs(crate::barriers::weight::further(kind == MESH, max));
                list.list.ExecuteIndirect(
                    signature,
                    max,
                    &*bounded,
                    at,
                    counter.as_ref().map(|(buffer, _)| &**buffer),
                    counter.as_ref().map_or(0, |&(_, at)| at),
                )
            }
        };
        if kind == MESH && crate::pipeline::is_pair(self.pipeline as This) {
            crate::pairdrawn::drawn(true);
        }
        if turn == crate::meshfence::Turn::Alone {
            crate::meshfence::barrier(list);
        }
        // (`crate::barriers::twins`: the title's draws write no texture its barriers left for reads)
        if held {
            list.list.twins_held_on();
        }
        drop(card);
        if apart {
            crate::rt::gathers::after(list);
        }
        #[cfg(feature = "diagnostics")]
        crate::passrec::after(list, recorded);
        #[cfg(feature = "diagnostics")]
        self.cells_after(list, cells);
        #[cfg(feature = "diagnostics")]
        self.note_views(list, kind == DISPATCH, Some(unclamped.then_some((arguments, len))));
        if kind == DISPATCH {
            crate::counts::add(crate::counts::Of::Dispatched);
            if crate::rr::raw::live() {
                self.raw_reflections(list, p, counter.as_ref().map(|(buffer, at)| (&**buffer, *at)));
            }
            if crate::ambient::armed() {
                self.light_without_rays(list, p);
            }
        } else {
            crate::counts::add(crate::counts::Of::Drawn);
        }
        true
    }
}

/// The thread groups that hold `threads` threads in each dimension of a
/// compute pipeline's program: each count divided by the console program's
/// group size, rounded up. The host starts every lane of the last group.
fn groups_of(p: &HostPipeline, threads: [u32; 3]) -> [u32; 3] {
    let Some(stage) = p.stages.first() else { return threads };
    let Some(group) = stage.translated().threads.filter(|g| !g.contains(&0)) else {
        once!(
            pipeline = %p.name,
            "dispatch: counted in threads, of a program without a thread-group size; the counts are dispatched as \
             groups"
        );
        return threads;
    };
    std::array::from_fn(|d| threads[d].div_ceil(group[d]))
}

/// Diagnostics: indirect dispatches of programs with a group base executed
/// as made, by [`crate::indirect::Bound`], and those split, by program.
#[cfg(feature = "diagnostics")]
static BASED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
#[cfg(feature = "diagnostics")]
static SPLIT_BY: std::sync::Mutex<Option<std::collections::HashMap<String, u64>>> = std::sync::Mutex::new(None);

/// Diagnostics: an indirect dispatch of a program with a group base,
/// executed as made by its count's bound (`exempt`), or split (`split`,
/// its pipeline).
#[cfg(feature = "diagnostics")]
fn note_based(exempt: Option<crate::indirect::Bound>, split: Option<&crate::pipeline::host::HostPipeline>) {
    if let Some(b) = exempt {
        BASED[b as usize].fetch_add(1, Ordering::Relaxed);
    }
    if let Some(p) = split {
        let hash = p.stages.first().map_or("?", |s| s.shader.hash.as_str());
        let mut by = SPLIT_BY.lock().unwrap_or_else(|e| e.into_inner());
        let by = by.get_or_insert_with(Default::default);
        match by.get_mut(hash) {
            Some(n) => *n += 1,
            None => {
                by.insert(hash.to_owned(), 1);
            }
        }
    }
}

/// The split lines (diagnostics): indirect dispatches of programs with a
/// group base, executed as made or in parts, and the check of those
/// executed as made, per frame.
#[cfg(feature = "diagnostics")]
fn split_report(frames: f64) {
    let [cpu, writer, screen, unread] = [0, 1, 2, 3].map(|i| BASED[i].swap(0, Ordering::Relaxed) as f64 / frames);
    let mut by: Vec<(String, u64)> =
        SPLIT_BY.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default().into_iter().collect();
    by.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let split = by.iter().map(|(_, n)| *n).sum::<u64>() as f64 / frames;
    let most: Vec<String> = by.iter().take(16).map(|(h, n)| format!("{h} {:.1}", *n as f64 / frames)).collect();
    tracing::debug!(
        "  indirect dispatches of programs that take their first group's number, per frame: {:.1} executed as the \
         title made them ({cpu:.1} bounded by the CPU's caps, {writer:.1} by their writer's groups, {screen:.1} by \
         the screen's tiles, {unread:.1} with no bound read and nothing read that passes the limit); {split:.1} \
         executed in parts through our clamp pass ({} programs), by program, most first: {}",
        cpu + writer + screen + unread,
        by.len(),
        most.join(", "),
    );
    let asked = &crate::indirect::EXEMPT_ASKED;
    let [over, largest, tag] = [0, 1, 2].map(|i| asked[i].swap(0, Ordering::Relaxed));
    tracing::debug!(
        "  indirect records executed as made that asked more than 65,535 groups in a dimension (0 on a card that \
         cuts them; a program that does belongs in indirect.rs LONG): {:.1} per frame; the most groups in x one asked: \
         {largest}; a program one of them was of: {}",
        over as f64 / frames,
        if over == 0 { "none".to_owned() } else { format!("{tag:08x}") },
    );
}

/// [`crate::indirect::fold`] of a dispatch of too many groups in y, said in the log the first time, and the first time
/// that not all of them are given.
#[cold]
fn fold(asked: [u32; 3]) -> [u32; 3] {
    static SAID: std::sync::Once = std::sync::Once::new();
    let run = crate::indirect::fold(asked);
    SAID.call_once(|| {
        tracing::info!(
            ?asked,
            ?run,
            "dispatch: the leaves that come off plants ask for more than 65,535 groups in y, which come in z as well (said once)"
        );
    });
    if crate::indirect::is_held(asked, run) {
        once!(?asked, ?run, "dispatch: the leaves that come off plants ask for more groups than are given, there are fewer leaves (said once)");
    }
    run
}

/// Where a compute pipeline's program takes the number of its first thread
/// group (`leonida_shader::emit::USER_GROUP_BASE`): the root parameter of
/// its user data and the dword in it.
fn group_base(p: &crate::pipeline::host::HostPipeline) -> Option<(u32, u32)> {
    let stage = p.stages.first().filter(|_| p.compute)?;
    let (param, _) = stage.user_data?;
    let base = RootType::Other(leonida_shader::emit::USER_GROUP_BASE);
    let word = stage.translated().host.user_data.iter().find(|u| u.root == base)?;
    Some((param, word.index))
}

/// A buffer the list being recorded holds until its reset, because its copy
/// was asked for there (`Shadow::refresh`): named past the borrow it was found
/// by, with no reference counted. (The arguments
/// of the title's indirect draws lie in a few buffers, and each thread drew
/// from them thousands of times a frame with one taken and let go.)
struct HeldByList(std::mem::ManuallyDrop<ID3D12Resource>);

impl HeldByList {
    fn new(buffer: &ID3D12Resource) -> Self {
        use windows::core::Interface;
        // SAFETY: a live buffer's pointer, which is never released here.
        Self(std::mem::ManuallyDrop::new(unsafe { ID3D12Resource::from_raw(buffer.as_raw()) }))
    }
}

impl std::ops::Deref for HeldByList {
    type Target = ID3D12Resource;
    fn deref(&self) -> &ID3D12Resource {
        &self.0
    }
}

/// The host command signature for one argument of `kind` with records
/// `stride` bytes apart (no root arguments, so no root signature), made
/// once and kept for the run: found with no lock and lent, not counted. (Every
/// recording thread executes with the same two or three, thousands of times a
/// frame: a reference taken and let go each time was a line of memory they
/// passed between them, 17 ns alone and some 200 on four threads.)
fn host_signature(kind: u32, stride: u32) -> Option<&'static ID3D12CommandSignature> {
    static MADE: Signatures = Signatures { made: [const { std::sync::OnceLock::new() }; 32], more: std::sync::Mutex::new(Vec::new()) };
    MADE.get((kind, stride), || host_signature_made(kind, stride))
}

/// Command signatures by the kind of their argument and its stride: each set
/// once, at the first place that is empty, under the lock of the others (more
/// than there are places: none seen).
struct Signatures<T: 'static = ID3D12CommandSignature> {
    made: [std::sync::OnceLock<((u32, u32), T)>; 32],
    more: std::sync::Mutex<Vec<&'static ((u32, u32), T)>>,
}

impl<T> Signatures<T> {
    fn find(&self, key: (u32, u32)) -> Option<&T> {
        self.made.iter().map_while(|m| m.get()).find(|(k, _)| *k == key).map(|(_, s)| s)
    }

    /// The one of `key`, made now by `make` if it is not there.
    fn get(&self, key: (u32, u32), make: impl FnOnce() -> Option<T>) -> Option<&T> {
        if let Some(found) = self.find(key) {
            return Some(found);
        }
        let mut more = self.more.lock().unwrap_or_else(|e| e.into_inner());
        // (Made by another thread since.)
        if let Some(found) = self.find(key).or_else(|| more.iter().find(|(k, _)| *k == key).map(|(_, s)| s)) {
            return Some(found);
        }
        let made = (key, make()?);
        match self.made.iter().find(|m| m.get().is_none()) {
            Some(place) => Some(&place.get_or_init(|| made).1),
            None => {
                let made: &'static ((u32, u32), T) = Box::leak(Box::new(made));
                more.push(made);
                Some(&made.1)
            }
        }
    }
}

/// The signature of a dispatch by a buffer that holds one.
pub(crate) fn dispatch_signature() -> Option<&'static ID3D12CommandSignature> {
    host_signature(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH.0 as u32, size_of::<[u32; 3]>() as u32)
}

fn host_signature_made(kind: u32, stride: u32) -> Option<ID3D12CommandSignature> {
    let argument = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE(kind as i32),
        ..Default::default()
    };
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: stride,
        NumArgumentDescs: 1,
        pArgumentDescs: &argument,
        NodeMask: 0,
    };
    let mut signature: Option<ID3D12CommandSignature> = None;
    // SAFETY: a description of one argument; no root arguments.
    let result = unsafe {
        crate::host::host()?.device.CreateCommandSignature(
            &desc,
            None::<&ID3D12RootSignature>,
            &mut signature,
        )
    };
    if let Err(e) = result {
        once!(error = %e, kind, stride, "host command signature: refused");
        return None;
    }
    let signature = signature?;
    #[cfg(feature = "diagnostics")]
    crate::passes::signature(&signature, kind);
    Some(signature)
}

/// For the table at `table`, the entries among the shader's half places
/// there (`halves`, their dwords, `HostShader::half_views`) whose view has
/// an unsigned twin (`crate::halves::twin`): (entry, view, twin). Each half
/// place's view is counted by its format (`crate::halves::looked`).
fn half_twins(
    heap: &crate::descriptor::Heap,
    live: &crate::descriptor::stage::Live,
    table: u64,
    halves: &[u32],
) -> Vec<(u32, View, View)> {
    let mut twins = Vec::new();
    for &dword in halves {
        let k = dword / 8;
        let handle = table + u64::from(k) * 32;
        // (An entry past the heap's end has no record: the list names the null slot.)
        let view = if heap.index(handle).is_none() {
            None
        } else if let Some(r) = crate::descriptor::staged_record(handle)
            && let Some(taken) = crate::descriptor::stage::find(&r, live)
        {
            Some(taken.view().clone())
        } else {
            crate::descriptor::view(handle)
        };
        if let Some(twin) = crate::halves::looked(view.as_ref())
            && let Some(view) = view
            && !twins.iter().any(|w: &(u32, View, View)| w.0 == k)
        {
            twins.push((k, view, twin));
        }
    }
    twins
}

/// The entries of `built` named by their bytes' place that a stage reads and
/// whose word its program takes as a slot alone (`slot_views`: every entry of
/// the table if `every`, those of `bits`), each with the class the layout
/// names it as. None of the entries is looked at where the program takes none
/// so ([`crate::perf_flags::slot_views_asked`]).
fn slot_views(how: crate::perf_flags::Short, built: &Built, every: bool, bits: &[u64], reads: &Reads<'_>) -> Vec<(u32, ResourceType)> {
    use crate::perf_flags::Short;
    let asked = every || bits.iter().any(|&w| w != 0);
    if how == Short::On && !asked {
        return Vec::new();
    }
    let viewed: Vec<(u32, ResourceType)> = built
        .bytes
        .iter()
        .filter(|&&k| {
            let slot = bits.get(k as usize / 64).is_some_and(|w| w & 1 << (k % 64) != 0);
            (every || slot) && reads.has(u32::from(k))
        })
        .filter_map(|&k| Some((u32::from(k), entry_kind(*built.entries.get(usize::from(*built.at.get(k as usize)?).checked_sub(1)?)?))))
        .collect();
    if how == Short::Check {
        static CHECKED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
        crate::perf_flags::checked("LEONIDA_SLOT_VIEWS_ASKED", &CHECKED, asked || viewed.is_empty());
    }
    viewed
}

/// Views of the fed heap's bytes a list's later binds used again since the
/// last line (`LEONIDA_LIST_BYTE_VIEWS`); those made are `N::ByteViews`.
pub(crate) static BYTE_VIEWS_AGAIN: AtomicU64 = AtomicU64::new(0);

/// [`BYTE_VIEWS_AGAIN`] a frame, with the logged report.
pub(crate) fn byte_views_line(frames: f64) {
    if frames > 0.0 && crate::perf_flags::list_byte_views() {
        tracing::info!(
            "views of the fed heap's bytes (LEONIDA_LIST_BYTE_VIEWS), per frame over {frames:.0} frames: {:.1} used again \
             in their list, none made",
            BYTE_VIEWS_AGAIN.swap(0, Ordering::Relaxed) as f64 / frames
        );
    }
}

/// The kind a list's entry is made readable as: its class in the table's
/// layout ([`Built::entries`]).
fn entry_kind(entry: u32) -> ResourceType {
    match entry >> crate::tablefill::CLASS_SHIFT & 3 {
        crate::tablefill::SRV => ResourceType::Srv,
        crate::tablefill::UAV => ResourceType::Uav,
        _ => ResourceType::Cbv,
    }
}

/// [`crate::descriptor::stage::take`], counted with a phase's work (`crate::phasework`).
#[inline]
fn first_named(r: &crate::descriptor::Record, live: &crate::descriptor::stage::Live) -> crate::descriptor::stage::Got {
    use crate::descriptor::stage::{Found, Got, take};
    use crate::phasework::{Count, Kind};
    let _work = crate::phasework::enter(Kind::FirstViews);
    let got = take(r, live);
    if let Got::Staged(taken) = &got {
        let how = match (taken.made, taken.found) {
            (true, _) => Count::FirstMade,
            (false, Found::Table) => Count::FirstKept,
            (false, Found::Carried) => Count::FirstCarried,
            (false, Found::Fallback) => Count::FirstByAddress,
        };
        crate::phasework::count(how, 1);
    }
    got
}

/// The word of the table entry of record `r` if it carries bytes of
/// the fed heap (`crate::descriptor::stage::carried_bytes`): their place in
/// the heap view (`leonida_shader::emit::BYTES_IN_HEAP`), and the list's
/// read of them noted, as for a table's constants ([`table_constants`]):
/// they are complete before the list is closed, and its submission goes
/// behind their copies. No view is made and nothing is held; the word
/// stands while the list does. None for any other record, and for bytes the
/// heap view does not show on 16 bytes (or with no heap view): that entry
/// is a view like any other.
fn bytes_word(list: &HostList, host: &crate::descriptor::host::HostHeap, r: &crate::descriptor::Record) -> Option<u32> {
    let (at, len) = crate::descriptor::stage::carried_bytes(r)?;
    let units = host.heap_view(at, len)?;
    let copy = crate::heapfeed::copy_holding(at, u64::from(len))?;
    copy.refresh(list, at, u64::from(len), Ask::sized(Who::TableSrv, u64::from(len)));
    Some(leonida_shader::emit::BYTES_IN_HEAP | units)
}

/// A list's entry (its index and class) with what a walk found: what its
/// word is ([`Own`]), whether its work is owed again ([`OWED`]) and how long
/// the work done stands ([`Lasts`]).
fn walked(entry: u32, found: &Entry) -> u32 {
    entry & !(3 << OWN_SHIFT | OWED | 3 << LASTS_SHIFT)
        | (found.own as u32) << OWN_SHIFT
        | if found.owed { OWED } else { 0 }
        | (found.lasts as u32) << LASTS_SHIFT
}

impl Built {
    /// Sets `owed` and `owing` by the entries that are [`OWED`].
    fn owe(&mut self) {
        self.owing.clear();
        self.owing.resize(self.words.len().div_ceil(64), 0);
        self.owed = 0;
        for &e in &self.entries {
            if e & OWED != 0 {
                let k = (e & crate::tablefill::INDEX) as usize;
                self.owing[k / 64] |= 1 << (k % 64);
                self.owed += 1;
            }
        }
    }

    /// Whether the entry at slot `k` of the table is owed.
    fn owes(&self, k: u32) -> bool {
        self.owing.get(k as usize / 64).is_some_and(|w| w & 1 << (k % 64) != 0)
    }
}

/// How long the work of `readable`'s answer stands; with none, it is owed
/// at every read.
fn lasts_of(steady: Option<Steady>) -> Lasts {
    steady.map_or(Lasts::Counts, Steady::lasts)
}

/// What a depth view does with its texture: `DEPTH_READ` if the view
/// writes no plane the format has (the title's read-only flags, with
/// which the host view is made), else `DEPTH_WRITE`
/// (`State::targets_used` notes each).
fn depth_state(texture: &ID3D12Resource, desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>) -> u32 {
    // D16_UNORM and D32_FLOAT: depth formats without a stencil plane.
    const ONE_PLANE: [i32; 2] = [55, 40];
    let Some(desc) = desc else {
        return DEPTH_WRITE;
    };
    let format = if desc.Format.0 == 0 {
        // SAFETY: a live texture; a view without a format has its own.
        unsafe { texture.GetDesc() }.Format.0
    } else {
        desc.Format.0
    };
    let mut needed = D3D12_DSV_FLAG_READ_ONLY_DEPTH.0;
    if !ONE_PLANE.contains(&format) {
        needed |= D3D12_DSV_FLAG_READ_ONLY_STENCIL.0;
    }
    if desc.Flags.0 & needed == needed {
        DEPTH_READ
    } else {
        DEPTH_WRITE
    }
}

/// `staged`: the staged view the list took for `view`. What its making
/// resolved is used in place of resolving the view again: a buffer view's
/// copy (`crate::descriptor::stage`'s `Answer`), and what a use of a texture
/// view finds it to be (`crate::descriptor::host::TextureUse`: the view a
/// placed one stands for, the host copy, a cast, an alias). What is left
/// here is the list's and the command's: the note of the use, an alias's
/// copy, the cast's read or write, the twin's hold. Returns what a later use
/// of the view in the same list needs ([`Steady`]); none: all of this again.
///
/// A buffer view's copy whose card buffer is the layer's
/// (`Shadow::only_held`: the fed heap, pieces, memory the GPU owns, a
/// buffer object's copy) needs of the list only that it hold the copy
/// (`Shadow::owned_use`), so the answer stands while the list does; of a
/// buffer object's copy, until a write lock on an object opens (the use
/// under an open lock is noted, `crate::bufobj::opened`). Any other copy
/// gets its refresh step, which stands until the list's refreshes are
/// emptied. Shaders' writes through a copy whose writes do not stay are
/// declared at every use.
fn readable(
    list: &HostList,
    kind: ResourceType,
    view: &View,
    staged: Option<&crate::descriptor::stage::Taken>,
) -> Option<Steady> {
    let _work = crate::phasework::enter(crate::phasework::Kind::Readable);
    #[cfg(feature = "diagnostics")]
    use crate::descriptor::host::drawstat;
    #[cfg(feature = "diagnostics")]
    let _timed = drawstat::span(drawstat::READABLE, drawstat::READABLE_T);
    #[cfg(feature = "diagnostics")]
    crate::texevents::picked(view);
    #[cfg(feature = "diagnostics")]
    if let View::Shader(resource, _) = view
        && crate::descriptor::host::is_texture_view(view)
    {
        crate::texevents::drawn_object(*resource as crate::object::This);
    }
    // Diagnostics: what the ask found.
    #[cfg(feature = "diagnostics")]
    let mut found = drawstat::OTHER;
    const UNORDERED_ACCESS: u32 = 0x8;
    // A view of nothing: nothing to make readable, now or later.
    if crate::descriptor::stage::of_nothing(view) {
        #[cfg(feature = "diagnostics")]
        drawstat::add(found, 1);
        return Some(Steady::Any);
    }
    let mut steady = None;
    // A texture view's resolution, kept by its staged view.
    let kept = staged.and_then(crate::descriptor::stage::Taken::texture);
    #[cfg(feature = "diagnostics")]
    if let Some(kept) = kept {
        use crate::descriptor::host::texture_check;
        drawstat::add(drawstat::TEXTURE_KEPT, 1);
        texture_check::compare(view, kept);
    }
    let fresh_placed;
    let placed = match kept {
        Some(kept) => kept.placed.as_ref(),
        None => {
            fresh_placed = crate::descriptor::host::placed_texture(view);
            fresh_placed.as_ref()
        }
    };
    let view = placed.unwrap_or(view);
    // Buffer views read title memory: their range is copied at submission;
    // what shaders write through unordered access goes back to it after.
    let fresh;
    let copy = match staged.and_then(crate::descriptor::stage::Taken::answer) {
        Some((resolved, _stamp, _range)) => {
            #[cfg(feature = "diagnostics")]
            {
                drawstat::add(drawstat::RESOLVED_STAGED, 1);
                let (shadow, address, len) = resolved;
                let now = crate::descriptor::host::buffer_copy(view);
                resolved_check::compare(
                    Asker::TableView.words(),
                    "the staged view",
                    address,
                    len,
                    _stamp,
                    Some(_range),
                    Some((shadow, address, len)),
                    now.as_ref().map(|(s, a, l)| (&**s, *a, *l)),
                );
            }
            resolved.0.used_again();
            Some(resolved)
        }
        // A view of a texture has no buffer copy.
        None if kept.is_some() => None,
        None => {
            #[cfg(feature = "diagnostics")]
            if crate::descriptor::host::buffer_range(view).is_some_and(|r| r.1 > 0) {
                drawstat::add(drawstat::FINDS + Asker::TableView as usize, 1);
            }
            fresh = crate::descriptor::host::buffer_copy(view);
            fresh.as_ref().map(|(copy, address, len)| (&**copy, *address, *len))
        }
    };
    if let Some((shadow, address, len)) = copy {
        let who = match kind {
            ResourceType::Srv => Who::TableSrv,
            ResourceType::Uav => Who::TableUav,
            ResourceType::Cbv => Who::TableCbv,
            _ => Who::TableOther,
        };
        // Shaders' writes through it stay in the buffer, with nothing to
        // declare: the fed heap. Through any other copy they are declared at
        // every use.
        let declared = kind == ResourceType::Uav && !shadow.writes_stay();
        if shadow.only_held() {
            let _first = shadow.owned_use(list, address, len, Ask::sized(who, len));
            steady = match (shadow.uploaded(), declared) {
                (_, true) => None,
                (true, false) => Some(Steady::Object),
                (false, false) => Some(Steady::Held { writes: shadow.writes_stay() }),
            };
            #[cfg(feature = "diagnostics")]
            {
                found = drawstat::BUFFER_OWNED;
                drawstat::add(if _first { drawstat::OWNED_FIRST } else { drawstat::OWNED_AGAIN }, 1);
                drawstat::add(drawstat::OWNED_OBJECT, u64::from(matches!(steady, Some(Steady::Object))));
            }
        } else {
            shadow.refresh(list, address, len, Ask::sized(who, len));
            if !declared {
                steady = Some(Steady::Read);
            }
            #[cfg(feature = "diagnostics")]
            {
                found = drawstat::BUFFER_REFRESH;
                drawstat::add(drawstat::REFRESHES, 1);
            }
        }
        #[cfg(feature = "diagnostics")]
        drawstat::add(drawstat::UNORDERED_DECLARED, u64::from(declared));
        if kind == ResourceType::Uav {
            // A shader that cannot store to buffers leaves the range as
            // the title has it: nothing to find afterwards.
            if STORES.get() {
                crate::fedsame::declared(address, len);
                shadow.gpu_writes(list, address, len);
            } else {
                #[cfg(feature = "diagnostics")]
                {
                    crate::copystat::add(crate::copystat::C::GpuWritesLeftOut, 1);
                    crate::copystat::add(crate::copystat::C::GpuWritesLeftOutBytes, len);
                }
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    if found == drawstat::OTHER && view.is_buffer() {
        found = drawstat::BUFFER_NONE;
    }
    // A texture view's host side, asked by the uses below that read it
    // (`crate::descriptor::host::TextureSide`) unless it was kept.
    let mut asked = None;
    match (view, kind) {
        (View::Shader(resource, _), ResourceType::Srv) => {
            #[cfg(feature = "diagnostics")]
            if found == drawstat::OTHER {
                found = drawstat::TEXTURE;
            }
            let this = *resource as This;
            // Its host side: whether it is a view the title placed in
            // another format that is a view of the texture the host writes
            // there (`crate::formatviews`), its host copy, and an alias.
            let side = match kept {
                Some(kept) => &kept.side,
                None => &*asked.insert(crate::descriptor::host::TextureSide::of(view, placed.is_some())),
            };
            #[cfg(feature = "diagnostics")]
            drawstat::add(drawstat::TEXTURE_RESOLVED, u64::from(side.copy.is_some()));
            // A view the title placed, in another format, in the memory of
            // a texture the host writes: that texture's texels, copied on
            // the host (title memory does not have them).
            let alias = side.alias.map(|source| source as This);
            let aliased = alias.is_some_and(|source| crate::texture::alias(list, this, source));
            // Diagnostics: a use of a texture the title fills.
            #[cfg(feature = "diagnostics")]
            if !aliased
                && let Some(copy) = &side.copy
                && copy.title_written()
            {
                crate::texture::used(this);
            }
            #[cfg(not(feature = "diagnostics"))]
            let _ = aliased;
            #[cfg(feature = "diagnostics")]
            let mut trace_first_use = false;
            #[cfg(not(feature = "diagnostics"))]
            let trace_first_use = false;
            if let Some(copy) = &side.copy {
                // Read through a view in another format by a command that
                // also writes it (`CS_ScreenProbes_PrefilterRadianceMips`):
                // the command's use of it is the write, as the console
                // reads the memory as it is.
                let written_here = side.cast && CAST_USE.with_borrow_mut(|c| c.read(*resource));
                if !written_here {
                    const SHADER_READ: u32 = 0x40 | 0x80;
                    list.uses(this, copy, SHADER_READ);
                    #[cfg(feature = "diagnostics")]
                    if staged.is_some()
                        && !aliased
                        && alias.is_none()
                        && !side.cast
                        && placed.is_none()
                        && copy.rest().is_none()
                        && copy.first_use_id != 0
                    {
                        list.first_use_candidate(copy.first_use_id);
                        trace_first_use = true;
                    }
                }
                // Read again in the list, the note stands until a texture
                // of the list is written: but a view placed by the title,
                // an alias's copy, and a depth texture (a draw between may
                // write it) are asked at every use.
                const DEPTH_STENCIL: u32 = 0x2;
                if !trace_first_use
                    && placed.is_none()
                    && alias.is_none()
                    && copy.flags() & DEPTH_STENCIL == 0
                {
                    steady = Some(Steady::Texture);
                }
            }
            #[cfg(feature = "diagnostics")]
            if let Some(copy) = &side.copy {
                // SAFETY: a live resource.
                let d = unsafe { copy.texture.GetDesc() };
                crate::skinstat::read(*resource as usize, &d);
                if d.Flags.0 & 7 == 0 {
                    tracing::trace!(
                        resource = format_args!("{resource:#x}"),
                        ?d,
                        "texture read: a shader reads a texture the title fills"
                    );
                }
            }
        }
        (View::Unordered(resource, _, _), ResourceType::Uav) => {
            #[cfg(feature = "diagnostics")]
            if found == drawstat::OTHER {
                found = drawstat::TEXTURE_UNORDERED;
            }
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(*resource as This);
            // Its host side: its host copy and a depth texture's twin.
            let side = match kept {
                Some(kept) => &kept.side,
                None => &*asked.insert(crate::descriptor::host::TextureSide::of(view, placed.is_some())),
            };
            #[cfg(feature = "diagnostics")]
            if let Some(copy) = &side.copy {
                drawstat::add(drawstat::TEXTURE_RESOLVED, 1);
                // SAFETY: a live resource.
                let d = unsafe { copy.texture.GetDesc() };
                crate::skinstat::written(*resource as usize, &d);
            }
            if let Some(copy) = &side.copy {
                list.uses(*resource as This, copy, UNORDERED_ACCESS);
                match &side.twin {
                    // Unordered access to a depth texture is its colour
                    // twin's, which holds what the texture does from the
                    // title's barrier into that layout on
                    // (`HostList::twin_in`).
                    Some(twin) => list.holds_twin(twin),
                    None => CAST_USE.with_borrow_mut(|c| c.wrote(*resource)),
                }
            }
        }
        // A placed texture view its staged view resolved to itself: none of
        // the above applies, now or at a later read of the same staged view
        // (an object made at its address ends the view: `stage::changed`).
        (View::Placed(false, ..), ResourceType::Srv)
            if kept.is_some() && copy.is_none() && crate::descriptor::host::is_texture_view(view) && crate::perf_flags::placed_ready() =>
        {
            steady = Some(Steady::Kept);
        }
        _ => {}
    }
    #[cfg(feature = "diagnostics")]
    drawstat::add(found, 1);
    steady
}

/// A view in a few words (diagnostics builds).
#[cfg(feature = "diagnostics")]
fn describe(view: Option<&View>) -> String {
    let texture = |r: This| {
        crate::resource::host_made(r).map(|t| {
            // SAFETY: a live resource.
            let d = unsafe { t.GetDesc() };
            format!("{}x{} f{} flags {:#x} of {r:?}", d.Width, d.Height, d.Format.0, d.Flags.0)
        })
    };
    match view {
        None => "no view".into(),
        // A ray-tracing structure (dimension 11): its location.
        Some(View::Shader(0, Some(d))) if d[1] == 11 => {
            format!("structure at {:#x}", u64::from(d[4]) | u64::from(d[5]) << 32)
        }
        Some(v @ View::Shader(r, _)) => texture(*r as This)
            .unwrap_or_else(|| format!("buffer {:?}", crate::descriptor::host::buffer_range(v))),
        Some(v @ View::Unordered(r, ..)) => match texture(*r as This) {
            Some(t) => format!("uav texture {t}"),
            None => format!(
                "uav resource {r:#x} buffer {:?}",
                crate::descriptor::host::buffer_range(v)
            ),
        },
        Some(View::Placed(u, r, d)) => format!(
            "placed uav={u} dim {} {}x{} f{} layout {:#x} at {:#x}",
            r[0],
            u64::from(r[4]) | u64::from(r[5]) << 32,
            r[6],
            r[8],
            r[11],
            u64::from(d[10]) | u64::from(d[11]) << 32
        ),
        // The first four values, as a colour rectangle's constants are.
        Some(View::Constant(address, size)) if *size >= 16 => {
            describe_constant(*address, *size)
        }
        Some(v) => format!("{v:?}").chars().take(60).collect(),
    }
}

#[cfg(any(feature = "diagnostics", test))]
fn describe_constant(address: u64, size: u32) -> String {
    let label = format!("Constant({address:#x}, {size})");
    match crate::host::constant_preview(address as usize) {
        Some(values) => format!("{label} {values:?}"),
        None => label,
    }
}

#[cfg(test)]
mod constant_note_tests {
    use super::*;

    #[test]
    fn a_command_note_only_previews_constants_wholly_outside_taken_buffers() {
        let values = [1.0_f32, 2.0, 3.0, 4.0, 5.0];
        let address = values.as_ptr() as u64;
        let note = || describe_constant(address, 16);
        let label = format!("Constant({address:#x}, 16)");
        let preview = format!("{label} [1.0, 2.0, 3.0, 4.0]");
        // The adjacent four bytes belong to the GPU. The preview ends before them.
        assert!(crate::regions::take(address as usize + 16, 4));
        let adjacent = note();
        assert!(crate::regions::untake(address as usize + 16));
        assert_eq!(adjacent, preview);

        // Only the last float overlaps. Its CPU bytes are still readable.
        assert!(crate::regions::take(address as usize + 12, 4));
        let overlapping = note();
        assert!(crate::regions::untake(address as usize + 12));
        assert_eq!(overlapping, label);
        assert_eq!(note(), preview);
        assert_eq!(describe_constant(0, 16), "Constant(0x0, 16)");
    }
}

/// The console's own primitive topologies.
const TRIANGLE_FAN: u32 = 6;
const RECTANGLES: u32 = 17;
const LINE_LOOP: u32 = 18;
const QUADS: u32 = 19;
const QUAD_STRIP: u32 = 20;

/// What one draw or dispatch does with textures it may also read through
/// a view in another format ([`CAST_USE`]).
struct CastUse {
    written: Vec<usize>,
    /// Diagnostics: those read through such a view, and whether one is
    /// both (counted, `crate::formatviews::both_ways`).
    #[cfg(feature = "diagnostics")]
    read: Vec<usize>,
    #[cfg(feature = "diagnostics")]
    both: bool,
}

impl CastUse {
    fn clear(&mut self) {
        self.written.clear();
        #[cfg(feature = "diagnostics")]
        {
            self.read.clear();
            self.both = false;
        }
    }

    /// The command reads `texture` through a view in another format:
    /// whether it moved it to unordered access already.
    fn read(&mut self, texture: usize) -> bool {
        let written = self.written.contains(&texture);
        #[cfg(feature = "diagnostics")]
        {
            self.read.push(texture);
            self.both |= written;
        }
        written
    }

    /// The command moves `texture` to unordered access.
    fn wrote(&mut self, texture: usize) {
        self.written.push(texture);
        #[cfg(feature = "diagnostics")]
        if !self.read.is_empty() && self.read.contains(&texture) {
            self.both = true;
        }
    }
}

/// Fixed-function state, straight onto the host list.
pub(crate) fn viewports(list: &HostList, viewports: &[D3D12_VIEWPORT]) {
    // SAFETY: an open list.
    unsafe { list.list.RSSetViewports(viewports) };
}

pub(crate) fn scissors(list: &HostList, rects: &[RECT]) {
    // SAFETY: an open list.
    unsafe { list.list.RSSetScissorRects(rects) };
}

pub(crate) fn blend_factor(list: &HostList, factor: Option<&[f32; 4]>) {
    // SAFETY: an open list.
    unsafe { list.list.OMSetBlendFactor(factor) };
}

pub(crate) fn stencil_ref(list: &HostList, reference: u32) {
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || format!("STENCIL REF {reference:#x}"));
    // SAFETY: an open list.
    unsafe { list.list.OMSetStencilRef(reference) };
}

pub(crate) fn depth_bounds(list: &HostList, min: f32, max: f32) {
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || {
        format!("DEPTH BOUNDS {min}..{max}")
    });
    if crate::host::host().is_some_and(|h| h.depth_bounds()) {
        // SAFETY: an open list on a device that supports depth bounds.
        unsafe { list.list.OMSetDepthBounds(min, max) };
    }
}

fn emit_topology(list: &HostList, topology: u32) {
    let host = match topology {
        RECTANGLES => 4,
        TRIANGLE_FAN | LINE_LOOP | QUADS | QUAD_STRIP => {
            once!(topology, "topology: a console topology is drawn as a triangle list");
            4
        }
        t => t,
    };
    // SAFETY: an open list.
    unsafe {
        list.list
            .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(host as i32))
    };
}

fn f32_array_eq<const N: usize>(a: &[f32; N], b: &[f32; N]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn viewports_eq(a: &[D3D12_VIEWPORT], b: &[D3D12_VIEWPORT]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.TopLeftX.to_bits() == y.TopLeftX.to_bits()
                && x.TopLeftY.to_bits() == y.TopLeftY.to_bits()
                && x.Width.to_bits() == y.Width.to_bits()
                && x.Height.to_bits() == y.Height.to_bits()
                && x.MinDepth.to_bits() == y.MinDepth.to_bits()
                && x.MaxDepth.to_bits() == y.MaxDepth.to_bits()
        })
}

fn rects_eq(a: &[RECT], b: &[RECT]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.left == y.left && x.top == y.top && x.right == y.right && x.bottom == y.bottom)
}

#[cfg(test)]
mod fixed_state_tests {
    use super::*;

    #[test]
    fn f32_array_eq_is_bitwise_exact() {
        assert!(f32_array_eq(&[0.0, 1.0, -0.0, 2.5], &[0.0, 1.0, -0.0, 2.5]));
        assert!(!f32_array_eq(&[0.0, 1.0], &[-0.0, 1.0]));
        assert!(f32_array_eq(&[f32::NAN], &[f32::NAN]));
    }

    #[test]
    fn viewports_eq_checks_length_and_all_fields() {
        let vp = D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: 3840.0,
            Height: 2160.0,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        assert!(viewports_eq(&[vp], &[vp]));
        assert!(!viewports_eq(&[vp], &[vp, vp]));
        let mut neg_zero = vp;
        neg_zero.TopLeftX = -0.0;
        assert!(!viewports_eq(&[vp], &[neg_zero]));
        let mut diff_depth = vp;
        diff_depth.MaxDepth = 0.5;
        assert!(!viewports_eq(&[vp], &[diff_depth]));
    }

    #[test]
    fn empty_viewport_and_scissor_updates_are_never_suppressed() {
        let mut state = State::default();
        let vp = D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: 1920.0,
            Height: 1080.0,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let rect = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };

        // Empty cache + empty update must always emit (not suppressed).
        assert!(state.cache_viewports(&[]));
        assert!(state.cache_viewports(&[]));
        assert!(state.cache_scissors(&[]));
        assert!(state.cache_scissors(&[]));

        // Non-empty update emits once, then deduplicates.
        assert!(state.cache_viewports(&[vp]));
        assert!(!state.cache_viewports(&[vp]));
        assert!(state.cache_scissors(&[rect]));
        assert!(!state.cache_scissors(&[rect]));

        // Bitwise difference (-0.0 vs +0.0) must emit.
        let mut neg_vp = vp;
        neg_vp.TopLeftX = -0.0;
        assert!(state.cache_viewports(&[neg_vp]));
        assert!(!state.cache_viewports(&[neg_vp]));

        // Explicit empty update after non-empty must emit, clear cache, and let next non-empty emit.
        assert!(state.cache_viewports(&[]));
        assert!(state.cache_viewports(&[]));
        assert!(state.cache_viewports(&[vp]));

        assert!(state.cache_scissors(&[]));
        assert!(state.cache_scissors(&[]));
        assert!(state.cache_scissors(&[rect]));
    }

    #[test]
    fn pipeline_switch_and_clear_preserve_and_reset_cached_fixed_state() {
        let mut state = State::default();
        let vp = D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: 2560.0,
            Height: 1440.0,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let rect = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
        let blend = [1.0, 0.5, 0.25, 1.0];

        assert!(state.cache_topology(4));
        assert!(state.cache_viewports(&[vp]));
        assert!(state.cache_scissors(&[rect]));
        assert!(state.cache_blend_factor(Some(&blend)));
        assert!(state.cache_stencil_ref(0x7F));
        assert!(state.cache_depth_bounds(0.1, 0.9));

        // Pipeline switch keeps fixed-function cache intact for subsequent deduplication.
        state.set_pipeline(0xDEAD_BEEF as crate::object::This);
        assert!(!state.cache_topology(4));
        assert!(!state.cache_viewports(&[vp]));
        assert!(!state.cache_scissors(&[rect]));
        assert!(!state.cache_blend_factor(Some(&blend)));
        assert!(!state.cache_stencil_ref(0x7F));
        assert!(!state.cache_depth_bounds(0.1, 0.9));

        // State::clear() (on list reset) invalidates every fixed-function cache entry.
        state.clear();
        assert!(state.cache_topology(4));
        assert!(state.cache_viewports(&[vp]));
        assert!(state.cache_scissors(&[rect]));
        assert!(state.cache_blend_factor(Some(&blend)));
        assert!(state.cache_stencil_ref(0x7F));
        assert!(state.cache_depth_bounds(0.1, 0.9));
    }

    #[test]
    #[ignore = "benchmark"]
    fn benchmark_fixed_state_cache_and_qi() {
        use std::hint::black_box;
        use std::time::Instant;

        const CALLS: usize = 12_000;
        let mut state = State::default();
        let vp_a = D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: 2560.0,
            Height: 1440.0,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let vp_b = D3D12_VIEWPORT { Width: 1280.0, Height: 720.0, ..vp_a };
        let rect_a = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
        let rect_b = RECT { left: 0, top: 0, right: 1280, bottom: 720 };

        let t0 = Instant::now();
        let mut emitted = 0usize;
        for i in 0..CALLS {
            // ~22% unique changes (every ~9th call), ~78% duplicates matching observed frame traffic.
            let changed = i % 9 == 0;
            let vp = if changed && (i / 9) % 2 == 1 { vp_b } else { vp_a };
            let rect = if changed && (i / 9) % 2 == 1 { rect_b } else { rect_a };
            emitted += usize::from(state.cache_topology(if changed && (i / 9) % 2 == 1 { 3 } else { 4 }));
            emitted += usize::from(state.cache_viewports(black_box(&[vp])));
            emitted += usize::from(state.cache_scissors(black_box(&[rect])));
            emitted += usize::from(state.cache_stencil_ref(if changed && (i / 9) % 2 == 1 { 1 } else { 0 }));
            emitted += usize::from(state.cache_depth_bounds(0.0, if changed && (i / 9) % 2 == 1 { 0.5 } else { 1.0 }));
        }
        let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
        println!(
            "fixed_state_cache ({} setter checks across 5 states = {} total): {us:.1} us ({:.2} ns/check), emitted={emitted}",
            CALLS,
            CALLS * 5,
            (us * 1000.0) / (CALLS * 5) as f64
        );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A placed texture's slot settled in a list stands for its reads there
    /// alone: not through a texture written in it (nothing of the list's is
    /// behind it), but at another host list, and at another serial.
    #[test]
    fn only_a_nearly_invisible_fade_that_stores_nothing_waits_for_its_variant() {
        use super::faint;
        assert!(faint(0, false) && faint(1, false));
        assert!(!faint(2, false) && !faint(3, false) && !faint(4, false), "seen well enough: drawn whole meanwhile");
        assert!(!faint(0, true) && !faint(1, true), "what the first stage stores is needed");
    }

    /// A made-up mesh pipeline of the programs `hashes`, one sample. Its objects are fences of the software device, which a
    /// list that notes its calls is given; none without one.
    pub(crate) fn made_up(hashes: &[&str]) -> Option<HostPipeline> {
        use crate::pipeline::host::{Plan, Stage};
        use windows::Win32::Graphics::Direct3D12::{D3D12_FENCE_FLAG_NONE, ID3D12Fence, ID3D12PipelineState, ID3D12RootSignature};
        let gpu = crate::rr::software::warp()?;
        // SAFETY: plain creations.
        let fence = || unsafe { gpu.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE) }.unwrap().into_raw();
        let stage = |(n, hash): (usize, &&str)| Stage {
            shader: crate::pipeline::shader_for_test(["mesh", "pixel"][n], hash),
            user_data: None,
            root_cbvs: Vec::new(),
            table_lists: Vec::new(),
            root_constants: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            walks_listed: false,
            heap_structures: false,
            rays_miss: false,
            form: crate::pipeline::Form::Plain,
            plan: Plan {
                lists: false,
                table_lists: false,
                aligned_lists: false,
                plain_words: false,
                memory: false,
                structures: false,
                biased: [0; 4],
                structure_user: [None; leonida_shader::emit::sites::RTAS_VIEWS as usize],
                table_used: Vec::new(),
                tables: Vec::new(),
            },
            promoted: None,
        };
        Some(HostPipeline {
            compute: false,
            mesh: true,
            // SAFETY: owned objects that nothing asks for more than what every one has.
            pso: unsafe { ID3D12PipelineState::from_raw(fence()) },
            // SAFETY: as above.
            root: unsafe { ID3D12RootSignature::from_raw(fence()) },
            stages: hashes.iter().enumerate().map(stage).collect(),
            slots: 0,
            inputs: Vec::new(),
            rects: false,
            name: format!("{hashes:?}"),
            state: String::new(),
            samples: 1,
            sample_mask: u32::MAX,
            quad_stage: false,
            hair_views: None,
            capped: false,
            folds: false,
            far_windows: false,
            exposure: None,
            glass_rays: false,
            first_bind: Default::default(),
            first_alone: Default::default(),
            card_name: Default::default(),
        })
    }

    /// The pipelines set in a made-up list.
    fn set_in(log: &crate::host::pix_test_support::MockListLog) -> Vec<usize> {
        use crate::host::pix_test_support::MockListPixOp;
        log.ops.lock().unwrap().iter().filter_map(|op| if let MockListPixOp::SetPipelineState(at) = op { Some(*at) } else { None }).collect()
    }

    /// The draws in a made-up list, by their groups, or vertices and instances.
    fn drawn_in(log: &crate::host::pix_test_support::MockListLog) -> Vec<Vec<u32>> {
        use crate::host::pix_test_support::MockListPixOp;
        let numbers = |op: &MockListPixOp| match op {
            MockListPixOp::DispatchMesh(groups) => Some(groups.to_vec()),
            MockListPixOp::DrawInstanced([vertices, instances, ..]) => Some(vec![*vertices, *instances]),
            _ => None,
        };
        log.ops.lock().unwrap().iter().filter_map(numbers).collect()
    }

    /// The driver does a part of a pipeline's first use where the first list is sent that draws with it: an empty draw is
    /// one (`crate::barriers::recorder`'s `where_a_pipelines_first_use_takes_its_time`).
    #[test]
    fn a_base_bound_ahead_has_an_empty_draw() {
        crate::pipeline::apart::TEST_ON.set(Some(true));
        for (mesh, empty) in [(true, vec![0, 1, 1]), (false, vec![0, 0])] {
            let Some(mut p) = made_up(&[]) else { return eprintln!("no software device: not tried") };
            p.mesh = mesh;
            let key = ["0123456789abcdef0123456789abcd23", "0123456789abcdef0123456789abcd24"][usize::from(mesh)];
            let this = crate::pipeline::made_title_pipeline_for_test(key, None, p);
            let (list, log) = crate::host::pix_test_support::mock_host_list();
            let mut state = State::default();
            state.pipeline = this as usize;
            state.set_quad_mask(FAINT);
            for _ in 0..3 {
                assert!(state.masked_out(&list));
            }
            assert_eq!(drawn_in(&log), [empty], "mesh {mesh}");
            assert_eq!(*log.failures.lock().unwrap(), [""; 0]);
        }
    }

    /// The mesh dispatches in a made-up list: the root signature and the pipeline each found there, and its groups.
    fn found_in(log: &crate::host::pix_test_support::MockListLog) -> Vec<(usize, usize, u32)> {
        use crate::host::pix_test_support::MockListPixOp;
        let (mut root, mut pipeline, mut found) = (0, 0, Vec::new());
        for op in log.ops.lock().unwrap().iter() {
            match op {
                MockListPixOp::SetGraphicsRootSignature(at) => root = *at,
                MockListPixOp::SetPipelineState(at) => pipeline = *at,
                MockListPixOp::DispatchMesh([groups, ..]) => found.push((root, pipeline, *groups)),
                _ => {}
            }
        }
        found
    }

    /// The empty draw is the layer's own: neither the count of draws nor the title's query is told of it. The title's draws
    /// behind it, of another pipeline and of the same, find the list as they do where none was made.
    #[test]
    fn an_empty_draw_is_counted_nowhere_and_the_draws_behind_it_find_what_they_expect() {
        use crate::counts::{Of, here};
        let mut seen = Vec::new();
        for (ahead, keys) in [
            (true, ["0123456789abcdef0123456789abcd31", "0123456789abcdef0123456789abcd32"]),
            (false, ["0123456789abcdef0123456789abcd33", "0123456789abcdef0123456789abcd34"]),
        ] {
            crate::pipeline::apart::TEST_ON.set(Some(ahead));
            let Some(made) = keys.iter().map(|_| made_up(&[])).collect::<Option<Vec<_>>>() else {
                return eprintln!("no software device: not tried");
            };
            let objects: Vec<_> = made.iter().map(|p| (p.root.as_raw() as usize, p.pso.as_raw() as usize)).collect();
            let titles: Vec<_> =
                keys.iter().zip(made).map(|(key, p)| crate::pipeline::made_title_pipeline_for_test(key, None, p)).collect();
            let (list, log) = crate::host::pix_test_support::mock_host_list();
            crate::query::open_for_a_test(&list);
            let (mut state, before) = (State::default(), here(Of::Drawn));
            state.set_pipeline(titles[0]);
            state.set_quad_mask(FAINT);
            state.dispatch_mesh(&list, 9);
            assert_eq!(here(Of::Drawn), before, "counted as a draw");
            assert_eq!(crate::query::told_for_a_test(&list), (0, 0), "told to the title's query");
            for (title, groups) in [(1, 5), (0, 7), (1, 3)] {
                state.set_pipeline(titles[title]);
                state.dispatch_mesh(&list, groups);
            }
            assert_eq!((here(Of::Drawn) - before, crate::query::told_for_a_test(&list)), (3, (3, 3)));
            assert_eq!(*log.failures.lock().unwrap(), [""; 0]);
            let name = |(root, pipeline, groups)| (objects.iter().position(|&o| o == (root, pipeline)), groups);
            seen.push(found_in(&log).into_iter().map(name).collect::<Vec<_>>());
        }
        let behind = [(Some(1), 5), (Some(0), 7), (Some(1), 3)];
        assert_eq!(seen[0], [&[(Some(0), 0)][..], &behind[..]].concat());
        assert_eq!(seen[1], behind);
    }

    /// One pixel of the quad drawn, as a fade begins.
    const FAINT: u64 = 1;

    /// A fade begins with draws that are left out while there is no variant. The first of them has the base's first bind made,
    /// without a draw, and none asks for the variant: a frame does once the list was sent.
    #[test]
    fn a_nearly_invisible_draw_binds_its_base_ahead_and_asks_for_no_variant() {
        let Some(p) = made_up(&[]) else { return eprintln!("no software device: not tried") };
        crate::pipeline::apart::TEST_ON.set(Some(true));
        let at = p.pso.as_raw() as usize;
        let this = crate::pipeline::made_title_pipeline_for_test("0123456789abcdef0123456789abcd21", None, p);
        let p = crate::pipeline::host_pipeline(this).unwrap();
        let (list, log) = crate::host::pix_test_support::mock_host_list();
        let mut state = State::default();
        state.pipeline = this as usize;
        state.set_quad_mask(FAINT);
        assert!(state.masked_out(&list), "left out, as ever");
        assert!(!crate::pipeline::variant_asked_for(this), "asked for ahead of its base's first bind");
        assert!(p.first_bind.is_bound(), "its base is not bound");
        assert_eq!((set_in(&log), state.host_pipeline), (vec![at], at));
        assert!(!state.ahead, "the draws behind it are the title's again");
        assert!(state.masked_out(&list) && set_in(&log).len() == 1, "once");
        assert!(!crate::pipeline::variant_asked_for(this));

        // Off, or on another maker's card: as ever.
        crate::pipeline::apart::TEST_ON.set(Some(false));
        let this = crate::pipeline::made_title_pipeline_for_test("0123456789abcdef0123456789abcd22", None, made_up(&[]).unwrap());
        let mut state = State::default();
        state.pipeline = this as usize;
        state.set_quad_mask(FAINT);
        assert!(state.masked_out(&list) && crate::pipeline::variant_asked_for(this));
        assert_eq!((set_in(&log).len(), state.host_pipeline), (1, 0));
    }

    thread_local! {
        /// For the tests on this thread: whether its draws are at the render size.
        pub(super) static TEST_AT_RENDER_SIZE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    /// Beside a making: what may go without its pipeline while that is made, and no other, but for an empty draw.
    #[test]
    fn a_draw_that_may_go_without_its_pipeline_is_left_out_beside_a_making_and_no_other() {
        crate::pipeline::apart::TEST_ON.set(Some(true));
        let (geometry, shadow) = ((true, true, 1), (true, true, 0));
        for (n, (what, (depth, format, targets), play, at_size, compute, ahead, left_out)) in [
            ("geometry", geometry, true, true, false, false, true),
            ("geometry in a loading", geometry, false, true, false, false, false),
            ("geometry in a probe", geometry, true, false, false, false, false),
            ("a dispatch", geometry, true, true, true, false, false),
            ("a shadow", shadow, true, true, false, false, false),
            ("a shadow's empty draw", shadow, true, true, false, true, true),
        ]
        .into_iter()
        .enumerate()
        {
            crate::pipeline::TEST_IN_PLAY.set(Some(play));
            TEST_AT_RENDER_SIZE.set(Some(at_size));
            let programs = [format!("may go without {n}"), format!("may go without {n}, pixel")];
            let Some(p) = made_up(&[&programs[0], &programs[1]]) else { return eprintln!("no software device: not tried") };
            let state_of = crate::pipeline::state_for_a_test(depth, format, targets);
            let key = format!("0123456789abcdef0123456789abcd4{n}");
            let this = crate::pipeline::made_title_pipeline_for_test(&key, Some(state_of), p);
            let p = crate::pipeline::host_pipeline(this).unwrap();
            let (list, log) = crate::host::pix_test_support::mock_host_list();
            let mut state = State::default();
            state.pipeline = this as usize;
            state.ahead = ahead;
            let set = crate::pipeline::apart::beside_a_making_of([&programs[0], "another"], || state.sets_for(&list, p, None, compute));
            assert_eq!(set, !left_out, "{what}");
            let at = p.pso.as_raw() as usize;
            assert_eq!((set_in(&log), state.host_pipeline), if set { (vec![at], at) } else { (Vec::new(), 0) }, "{what}");
        }
    }

    /// A variant that is made, and would first be bound beside a making: none yet, as while it was made itself.
    #[test]
    fn a_variant_that_would_meet_a_making_is_not_used_yet() {
        crate::pipeline::apart::TEST_ON.set(Some(true));
        let [Some(base), Some(variant)] = [["put off", "put off, pixel"], ["put off", "put off, variant"]].map(|p| made_up(&p)) else {
            return eprintln!("no software device: not tried");
        };
        let at = variant.pso.as_raw();
        let this = crate::pipeline::made_title_pipeline_for_test("0123456789abcdef0123456789abcd51", None, base);
        crate::pipeline::variant_made_for_a_test(this, "0123456789abcdef0123456789abcd52", variant);
        let first = &crate::pipeline::host_pipeline(this).unwrap().first_bind;
        let used = || crate::pipeline::quad_pipeline(this, first).map(|v| v.pso.as_raw());
        assert_eq!(crate::pipeline::apart::beside_a_making_of(["put off", "another"], used), None);
        assert_eq!(used(), Some(at));
    }

    /// What binds ahead does so beside no making: no draw needs it yet.
    #[test]
    fn a_base_is_not_bound_ahead_beside_a_making() {
        let Some(p) = made_up(&["bound ahead", "bound ahead, pixel"]) else { return eprintln!("no software device: not tried") };
        crate::pipeline::apart::TEST_ON.set(Some(true));
        let this = crate::pipeline::made_title_pipeline_for_test("0123456789abcdef0123456789abcd25", None, p);
        let p = crate::pipeline::host_pipeline(this).unwrap();
        let ((list, log), mut state) = (crate::host::pix_test_support::mock_host_list(), State::default());
        state.pipeline = this as usize;
        crate::pipeline::apart::beside_a_making_of(["bound ahead", "its variant"], || {
            assert!(!crate::pipeline::apart::binds_ahead(p));
            state.binds_ahead(&list, p);
        });
        assert!(!p.first_bind.is_bound() && set_in(&log).is_empty() && state.host_pipeline == 0);
        assert!(crate::pipeline::apart::binds_ahead(p), "the making is over");
    }

    /// A draw that may go without a pipeline sets nothing beside a making; one that may not is set, and its list is to tell
    /// when it is sent.
    #[test]
    fn a_draw_left_out_beside_a_making_sets_nothing() {
        let Some(p) = made_up(&["left out", "left out, pixel"]) else { return eprintln!("no software device: not tried") };
        crate::pipeline::apart::TEST_ON.set(Some(true));
        let (list, log) = crate::host::pix_test_support::mock_host_list();
        crate::pipeline::apart::beside_a_making_of(["left out", "another"], || {
            assert!(!sets_pipeline(&list, &p, &p.pso, true, || true));
            assert!(set_in(&log).is_empty() && !p.first_bind.is_bound());
            assert!(sets_pipeline(&list, &p, &p.pso, true, || false));
        });
        assert_eq!(set_in(&log), [p.pso.as_raw() as usize]);
        assert!(p.first_bind.is_bound() && p.first_bind.sent_in().is_none());
        list.layouts_submitted();
        assert!(p.first_bind.sent_in().is_some());
    }

    /// A nearly invisible fade does not wait for a variant that was refused: it would never be drawn.
    #[test]
    fn a_fade_does_not_wait_for_a_variant_that_was_refused() {
        let this = crate::pipeline::refused_variant_for_test("0123456789abcdef0123456789abcd03");
        assert!(crate::pipeline::quad_pipeline(this, &FirstBind::default()).is_none());
        assert!(!variant_awaited(this, &FirstBind::default(), |_| true));
    }

    #[test]
    fn a_settled_placed_texture_stands_for_its_list_and_no_longer() {
        let (list, _log) = crate::host::pix_test_support::mock_host_list();
        let (srv, uav) = (ResourceType::Srv, ResourceType::Uav);
        let lasts = |seen: &mut Seen, list: &HostList, n, kind, texture| seen.ready(list, n, kind, texture).map(|l| l as u32);
        let mut seen = Seen::default();
        seen.begin(&list, 1);
        assert_eq!(lasts(&mut seen, &list, 70, srv, true), None);
        seen.made_ready(&list, 70, Steady::Kept);
        assert_eq!(lasts(&mut seen, &list, 70, srv, true), Some(Lasts::List as u32));
        // For a read as a texture, and of that slot alone.
        assert_eq!(lasts(&mut seen, &list, 70, uav, true), None);
        assert_eq!(lasts(&mut seen, &list, 70, srv, false), None);
        assert_eq!(lasts(&mut seen, &list, 71, srv, true), None);
        // One ready until a texture is written is another matter.
        seen.made_ready(&list, 71, Steady::Texture);
        assert_eq!(lasts(&mut seen, &list, 71, srv, true), Some(Lasts::Counts as u32));
        seen.begin(&list, 1);
        assert_eq!(lasts(&mut seen, &list, 70, srv, true), Some(Lasts::List as u32));
        // Another host list, then another serial.
        let (other, _log) = crate::host::pix_test_support::mock_host_list();
        assert_ne!(list.id(), other.id());
        seen.begin(&other, 1);
        assert_eq!(lasts(&mut seen, &other, 70, srv, true), None);
        seen.made_ready(&other, 70, Steady::Kept);
        seen.begin(&other, 2);
        assert_eq!(lasts(&mut seen, &other, 70, srv, true), None);
    }

    /// Leonida: a draw or dispatch dropped because a list keeps its pipeline out is counted apart, and only then;
    /// the per-frame line says the count when there is one, and nothing more when there is none.
    #[test]
    fn a_drop_for_a_listed_pipeline_is_counted_and_said() {
        let counter = AtomicU64::new(0);
        count_listed_in(&counter, false);
        assert_eq!(counter.load(Ordering::Relaxed), 0, "a drop for another reason");
        count_listed_in(&counter, true);
        count_listed_in(&counter, true);
        assert_eq!(counter.load(Ordering::Relaxed), 2);
        assert_eq!(listed_text(0), "");
        assert_eq!(listed_text(2), ", 2 since the last line for a pipeline listed bad or suspect");
        // A pipeline that is not one (no pipeline set) is never counted.
        assert!(!crate::pipeline::is_listed_out(std::ptr::null()));
    }

    /// Leonida (review C1/C2): a dispatch, direct or indirect, whose pipeline a list keeps out finds no host pipeline
    /// ([`host_or_listed`], what both sites ask) and is counted in [`LISTED`]. (The count is the whole process's: other
    /// tests count none, being without such a pipeline.)
    #[test]
    fn a_dispatch_of_a_listed_pipeline_is_counted() {
        let this = crate::pipeline::listed_title_pipeline_for_test("0123456789abcdef0123456789abcd02");
        assert!(crate::pipeline::is_listed_out(this));
        let before = LISTED.load(Ordering::Relaxed);
        assert!(host_or_listed(this).is_none());
        assert!(host_or_listed(this).is_none());
        assert!(LISTED.load(Ordering::Relaxed) >= before + 2);
        // No pipeline set: none, and not counted.
        assert!(!crate::pipeline::is_listed_out(std::ptr::null()));
    }

    /// Valid draws keep the exact products the unchecked code computed:
    /// `rects * 3 * stride` (vertices) and `rects * 6 * stride` (scratch).
    #[test]
    fn rects_scratch_len_keeps_valid_products() {
        for &(rects, stride) in &[
            (0u64, 16u64),
            (1, 16),
            (1, u64::MAX / 6),
            (1_431_655_765, 16),
            (u64::from(u32::MAX) / 3, 2),
            (1_000_000, 1024),
        ] {
            let vertex = rects.checked_mul(3).unwrap().checked_mul(stride).unwrap();
            let scratch = rects.checked_mul(6).unwrap().checked_mul(stride).unwrap();
            assert_eq!(rects_scratch_len(rects, 3, stride), Some(vertex));
            assert_eq!(rects_scratch_len(rects, 6, stride), Some(scratch));
        }
    }

    /// The evidence's inputs: `rects = u32::MAX / 3`, `stride = u32::MAX`.
    /// Pre-fix, `rects * 6 * stride` wrapped to a wrong small u64; the
    /// helper must refuse instead.
    #[test]
    fn rects_scratch_len_refuses_overflow() {
        let rects = u64::from(u32::MAX) / 3;
        let stride = u64::from(u32::MAX);
        assert_eq!(
            rects.checked_mul(6).and_then(|v| v.checked_mul(stride)),
            None,
            "the pre-fix unchecked product must overflow"
        );
        // The pre-fix unchecked `rects * 6 * stride` wraps to this wrong
        // small value: a tiny scratch buffer for a huge draw.
        assert_eq!(rects.wrapping_mul(6).wrapping_mul(stride), 18446744056529682434);
        assert_eq!(rects_scratch_len(rects, 6, stride), None);
        // The vertex product `rects * 3 * stride` does not overflow here
        // (it wraps only past u64::MAX at the scratch factor 6); the
        // helper keeps it exact.
        assert_eq!(
            rects_scratch_len(rects, 3, stride),
            Some(rects.wrapping_mul(3).wrapping_mul(stride))
        );
    }

    /// A scratch product that fits u64 but not u32 (the reviewer's case:
    /// `rects = 699_050`, `stride = 2_048`) must be refused by the u32 cap
    /// before `list.scratch`: `SizeInBytes` is u32, so an unchecked
    /// `scratch_len as u32` would truncate the view.
    #[test]
    fn rects_scratch_len_refuses_u32_narrowing() {
        let rects = 699_050u64;
        let stride = 2_048u64;
        let vertex = rects_scratch_len(rects, 3, stride).unwrap();
        let scratch = rects_scratch_len(rects, 6, stride).unwrap();
        // The vertex span fits u32 (the source limit), so only the scratch
        // cap catches this shape.
        assert!(vertex <= u64::from(u32::MAX));
        assert_eq!(vertex, 4_294_963_200);
        // The scratch product fits u64 but not u32: the pre-cap code would
        // truncate `scratch as u32` in `SizeInBytes`.
        assert!(scratch > u64::from(u32::MAX));
        assert_eq!(scratch, 8_589_926_400);
        assert_ne!(u64::from(scratch as u32), scratch, "the truncation is lossy");
        // The guard's condition refuses this draw.
        assert!(scratch > u64::from(u32::MAX));
    }

    /// The range guard's `first + count` is added in u32: a near-max `first`
    /// plus a small `count` wraps to a small range, so the guard passes and
    /// the GPU is handed a tiny vertex span for a draw whose vertices are at
    /// the end of the buffer. The helper must add in u64 and refuse.
    #[test]
    fn rectangles_vertices_fit_refuses_wrapping_range() {
        // Pre-fix, `first + count` wraps to 0x10, `0x10 * 4 = 64 <= 4096`,
        // so the u32 sum passed the guard.
        let (first, count, stride, size) = (0xFFFF_FFF0u32, 0x20u32, 4u64, 4096u64);
        assert_eq!(
            u64::from(first.wrapping_add(count)) * stride,
            64,
            "the pre-fix wrapped product must fit the buffer"
        );
        assert!(
            !vertices_fit(first, count, stride, size),
            "a range that wraps in u32 must be refused, not drawn"
        );
        // A well-formed draw keeps passing: no behavior change in range.
        assert!(vertices_fit(100, 300, 16, 6400));
    }

    #[test]
    fn forgetting_a_heap_drops_only_that_heaps_picks() {
        let (gone, kept) = (usize::MAX - 1, usize::MAX - 2);
        {
            let mut guard = HEAP_PICKS.lock().unwrap_or_else(|e| e.into_inner());
            let picks = guard.get_or_insert_with(Default::default);
            picks.insert(gone, Picks::default());
            picks.insert(kept, Picks::default());
        }

        forget_heap_at(gone);

        let guard = HEAP_PICKS.lock().unwrap_or_else(|e| e.into_inner());
        let picks = guard.as_ref().expect("the cache is made");
        assert!(!picks.contains_key(&gone), "the destroyed heap's picks must go");
        assert!(picks.contains_key(&kept), "another heap's picks must stay");
        drop(guard);
        forget_heap_at(kept);
    }

    /// A list's words lie in two places at most, one a form, and none holds words it had before.
    #[test]
    fn a_list_lies_apart_for_a_program_with_a_replacement() {
        let mut built = super::Built::default();
        assert_eq!((built.lies(false).0, built.lies(true).0), (0, 0), "not written");
        built.written(false, (7, 256));
        assert_eq!((built.lies(false), built.lies(true).0), ((7, 256), 0));
        // Copied for a replaced stage: the other stages' place stays.
        built.copied(true, (7, 512));
        assert_eq!((built.lies(false), built.lies(true)), ((7, 256), (7, 512)));
        let mut again = super::Built::default();
        again.copy_standing(&built);
        assert_eq!((again.lies(false), again.lies(true)), ((7, 256), (7, 512)));
        // Other words, written for a replaced stage: nowhere yet for the others.
        built.written(true, (9, 128));
        assert_eq!((built.lies(false).0, built.lies(true)), (0, (9, 128)));
    }

    /// Asking first whether a program takes any entry as a slot gives what
    /// looking at every entry gives, whichever entries those are.
    /// The list a new table is built from is that of the last table of its
    /// layout bound at the slot, or none of that layout: never an older one,
    /// and never one of a table nothing was drawn with.
    #[test]
    fn a_slot_keeps_the_last_list_of_each_layout() {
        use super::SlotTable;
        let mut random = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random >> 11) % n
        };
        for (layouts, most) in [(1u64, 3usize), (2, 3), (3, 3), (4, 3), (5, 3), (9, 3), (9, 8), (16, 15), (40, 15)] {
            let mut slot = SlotTable::default();
            // By layout, the number of the last table of it drawn with.
            let mut last = std::collections::HashMap::<u64, u32>::new();
            let (mut found, mut whole) = (0, 0);
            for table in 1..4_000u32 {
                let layout = 0x1000 * (1 + next(layouts));
                let fresh = slot.built.made && slot.built.layout == layout;
                let other = slot.turn_to(layout, most);
                assert!(!(fresh && other));
                // (What is looked for by is what stands there.)
                for (at, b) in slot.others.iter().enumerate() {
                    assert_eq!(slot.layouts[at], if b.made { b.layout } else { 0 });
                }
                let prior = std::mem::take(&mut slot.built.made);
                assert!(slot.others.len() <= most);
                let mut kept: Vec<u64> = slot.others.iter().filter(|b| b.made).map(|b| b.layout).collect();
                kept.sort_unstable();
                assert!(kept.windows(2).all(|w| w[0] != w[1]) && !kept.contains(&layout), "one of a layout: {kept:x?}");
                if prior && slot.built.layout == layout {
                    assert_eq!(slot.built.words, [last[&layout]], "table {table}");
                    found += 1;
                } else {
                    whole += 1;
                }
                // One in ten is bound and never read: the list is as it was, and stands for nothing.
                if next(10) != 0 {
                    (slot.built.layout, slot.built.words) = (layout, vec![table]);
                    slot.built.made = true;
                    last.insert(layout, table);
                }
            }
            if layouts <= most as u64 + 1 {
                assert!(found > whole * 4, "{layouts} layouts: {found} found, {whole} built whole");
            }
            // A list's end: nothing of it is taken over, the room stays.
            slot.reuse();
            assert!(!slot.built.made && slot.others.iter().all(|b| !b.made && b.words.is_empty()));
            assert!(!slot.turn_to(0x1000, most) && !slot.built.made);
        }
    }

    /// How far back a layout was bound at the slot: of the other layouts since, each once.
    #[test]
    fn a_layout_is_as_far_back_as_the_others_bound_since() {
        let mut slot = super::SlotTable::default();
        for layout in 1..=40 {
            slot.look_back(layout, false);
        }
        assert_eq!(slot.past.len(), 32);
        assert_eq!(slot.past[..3], [40, 39, 38]);
        slot.look_back(38, true);
        assert_eq!(slot.past[..4], [38, 40, 39, 37]);
        slot.look_back(2, false);
        assert_eq!((slot.past.len(), slot.past[0], slot.past[31]), (32, 2, 10));
    }

    /// Threads that ask for the same signatures at once are lent the same
    /// ones, each made once; one refused is asked for again, and what there is
    /// no place for is found all the same.
    #[test]
    fn a_signature_is_made_once_and_lent() {
        use super::Signatures;
        use std::sync::{Mutex, OnceLock};
        static MADE: Signatures<u32> = Signatures { made: [const { OnceLock::new() }; 32], more: Mutex::new(Vec::new()) };
        let made = AtomicU64::new(0);
        assert!(MADE.get((9, 9), || None).is_none());
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for i in 0..2_000u32 {
                        let key = (i % 5, 16);
                        let lent = MADE.get(key, || {
                            made.fetch_add(1, Ordering::Relaxed);
                            Some(key.0 * 100)
                        });
                        let lent = lent.expect("made");
                        assert_eq!(*lent, key.0 * 100);
                        assert!(std::ptr::eq(lent, MADE.get(key, || unreachable!("made already")).unwrap()));
                    }
                });
            }
        });
        assert_eq!(made.load(Ordering::Relaxed), 5);
        for again in [false, true] {
            for key in 0..40 {
                let lent = MADE.get((key, 0), || (!again).then_some(key));
                assert_eq!(lent, Some(&key), "{key}, asked again: {again}");
            }
        }
        assert_eq!(MADE.get((9, 9), || Some(7)), Some(&7), "refused once, asked again");
        assert_eq!(MADE.find((3, 16)), Some(&300));
    }

    /// What a phase's counts say of a list's readers: the entries that no stage bound with it reads, once the list is
    /// built anew or goes; a list nothing was noted of says nothing.
    #[test]
    fn the_entries_no_stage_reads_are_those_left_when_the_list_goes() {
        use super::{Built, Reads};
        let left = |built: &Built| {
            let bit = |k: u32| built.readers.get(k as usize / 64).is_some_and(|w| w & 1 << (k % 64) != 0);
            built.entries.iter().map(|e| e & crate::tablefill::INDEX).filter(|&k| !bit(k)).collect::<Vec<_>>()
        };
        fn reads<'a>(bits: &'a [u64], picks: &'a [u32]) -> Reads<'a> {
            Reads { named: &[], bits, picks, rooted: false, plain: false }
        }
        let mut built = Built::default();
        built.entries = [1, 3, 64, 130].map(|k| k | crate::tablefill::UAV << crate::tablefill::CLASS_SHIFT).to_vec();
        built.read_by(true, &reads(&[1 << 3], &[]));
        assert_eq!(left(&built), [1, 64, 130]);
        built.read_by(false, &reads(&[0, 1], &[130]));
        assert_eq!(left(&built), [1]);
        // (Built anew for a stage that reads none by name.)
        built.read_by(true, &reads(&[], &[1]));
        assert_eq!(left(&built), [3, 64, 130]);
        built.reuse();
        assert!(built.readers.is_empty());
    }

    #[test]
    fn slot_views_asked_first_are_those_looked_for() {
        use super::{Built, Reads, TableSlot, slot_views};
        use crate::perf_flags::Short;
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = || {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random >> 8
        };
        let (mut some, mut none) = (0, 0);
        for round in 0..2_000 {
            let n = 1 + next() as u32 % 150;
            let mut built = Built::default();
            built.at.resize(n as usize, 0);
            for k in 0..n {
                if next() % 2 == 0 {
                    continue;
                }
                built.entries.push(k | (next() as u32 % 3) << crate::tablefill::CLASS_SHIFT);
                built.at[k as usize] = built.entries.len() as u16;
                if next() % 2 == 0 {
                    built.bytes.push(k as TableSlot);
                }
            }
            let words = (n as usize).div_ceil(64);
            let named = vec![None; n as usize];
            let read: Vec<u64> = (0..words).map(|_| next()).collect();
            let picks: Vec<u32> = (0..n).filter(|_| next() % 20 == 0).collect();
            let reads = Reads { named: &named, bits: &read, picks: &picks, rooted: false, plain: false };
            // None (in two forms), some in the last word alone, or many; or every entry.
            let bits: Vec<u64> = match round % 4 {
                0 => Vec::new(),
                1 => vec![0; words],
                2 => (0..words).map(|w| if w + 1 == words { next() } else { 0 }).collect(),
                _ => (0..words).map(|_| next()).collect(),
            };
            let every = round % 12 < 2;
            let all = slot_views(Short::Off, &built, every, &bits, &reads);
            assert_eq!(slot_views(Short::On, &built, every, &bits, &reads), all, "round {round}");
            assert_eq!(slot_views(Short::Check, &built, every, &bits, &reads), all);
            if all.is_empty() { none += 1 } else { some += 1 }
        }
        assert!(some > 300 && none > 300, "{some} {none}");
    }

    #[test]
    fn recycled_clean_skips_redundant_clear_only_when_untouched() {
        use super::State;

        let mut state = Box::<State>::default();
        state.set_pipeline(0x1234 as crate::object::This);
        state.upload_block(0x1000, 64);
        state.clear_for_recycle();
        assert!(state.recycled_clean);
        assert!(state.upload_blocks.is_empty());

        // Inject a test-only probe into `upload_blocks` without calling `mark_used`
        // to prove an untouched `reset()` genuinely skips the duplicate `clear()`.
        state.upload_block(0x2000, 128);
        state.reset(0x5678 as crate::object::This);
        assert!(!state.recycled_clean);
        assert_eq!(state.pipeline, 0x5678);
        assert_eq!(state.upload_blocks.len(), 1);

        // `mark_used()` must force a full `clear()` on the following `reset()`.
        state.clear_for_recycle();
        state.upload_block(0x3000, 64);
        state.mark_used();
        assert!(!state.recycled_clean);
        state.reset(std::ptr::null());
        assert!(!state.recycled_clean);
        assert!(state.upload_blocks.is_empty());

        // `tables_done()` must also clear `recycled_clean` so `tables_gone` is reset.
        state.clear_for_recycle();
        state.tables_done();
        assert!(!state.recycled_clean);
        assert!(state.tables_gone);
        state.reset(std::ptr::null());
        assert!(!state.tables_gone);
    }

    #[test]
    fn recycled_clean_switched_off_clears_on_every_reset() {
        use super::State;

        // `LEONIDA_OPT_RECYCLED_CLEAN=0`: an untouched recycled state is
        // cleared again by its reset, as before the skip.
        let mut state = Box::<State>::default();
        state.clear_for_recycle();
        state.upload_block(0x2000, 128);
        state.reset_with(0x5678 as crate::object::This, false);
        assert!(!state.recycled_clean);
        assert!(state.upload_blocks.is_empty());
        assert_eq!(state.pipeline, 0x5678);
    }

    /// What a closed list keeps for the card stands until it has run, whatever
    /// the state it was recorded in is used for meanwhile.
    #[test]
    fn a_closed_list_keeps_what_the_card_needs_and_nothing_else() {
        use super::State;

        let mut state = Box::<State>::default();
        state.set_pipeline(0x1234 as crate::object::This);
        state.upload_block(0x1000, 64);
        // (Slots of no heap there is: given back to nobody.)
        state.dynamic.push((u64::MAX, 16, 4));
        let serial = state.live.begin();
        state.tables_gone = true;
        let mut bare = State::bare();
        state.leaves_to(&mut bare);
        state.clear_for_recycle();
        assert!(state.dynamic.is_empty() && state.live.serial() == 0 && !state.tables_gone && !state.is_bare());
        assert!(state.upload_blocks.is_empty() && state.pipeline == 0);
        assert!(bare.is_bare() && bare.dynamic == [(u64::MAX, 16, 4)] && bare.live.serial() == serial && bare.tables_gone);

        // The next list in the same state has a place of its own in the order of lists.
        let next = state.live.begin();
        assert!(next > serial && bare.live.serial() == serial);
        bare.has_run();
        assert!(bare.is_bare() && bare.dynamic.is_empty() && bare.live.serial() == 0 && !bare.tables_gone);
        assert_eq!(state.live.serial(), next);

        // One that something was set on after all is emptied whole, and stays bare.
        bare.set_pipeline(0x5678 as crate::object::This);
        bare.mark_used();
        bare.has_run();
        assert!(bare.is_bare() && bare.pipeline == 0 && bare.recycled_clean);
        state.live.end();
    }

    /// What the bits of a list's views cost on memory that came back from the
    /// card two frames later, and on that of the thread's list before: eight
    /// threads, each list's views named, asked for and emptied again.
    #[test]
    #[ignore = "micro-bench"]
    fn what_a_list_costs_in_a_state_long_gone_and_in_a_warm_one() {
        use super::State;
        use std::collections::VecDeque;

        const LISTS: usize = 6_000;
        // Two and a half frames of 230 lists, among eight threads.
        const AWAY: usize = 72;
        let run = |away: usize| -> f64 {
            let threads: Vec<_> = (0..8u64)
                .map(|t| {
                    std::thread::spawn(move || {
                        let mut states: VecDeque<Box<State>> = (0..away).map(|_| Box::default()).collect();
                        let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ t;
                        let began = std::time::Instant::now();
                        for _ in 0..LISTS {
                            let mut state = states.pop_front().unwrap();
                            state.reset(std::ptr::null());
                            for _ in 0..60 {
                                // A table's views lie together, somewhere in the title's heap.
                                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                                let table = (seed >> 33) as usize % 900_000;
                                for n in table..table + 19 {
                                    if !state.seen.named.test(n) {
                                        state.seen.named.set(n);
                                        state.seen.read.set(n);
                                    } else {
                                        std::hint::black_box(state.seen.texture.test(n));
                                    }
                                    state.seen.kept_texture.set(n);
                                }
                                state.scratch.words.extend(0..19);
                            }
                            state.clear_for_recycle();
                            states.push_back(state);
                        }
                        began.elapsed().as_secs_f64() / LISTS as f64
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).sum::<f64>() / 8.0 * 1e6
        };
        let [long, warm] = [run(AWAY), run(1)];
        println!("a list of 60 tables of 19 views: {long:.1} us in a state long gone, {warm:.1} in the one before");
        assert!(warm < long);
    }

    #[test]
    #[ignore = "microbenchmark: compares State::clear + reset vs clear_for_recycle + reset in release"]
    fn bench_recycled_clean_reset() {
        use std::hint::black_box;
        use std::time::Instant;
        use super::{Built, State};

        const ITERS: usize = 50_000;
        let pipe = 0x1234_usize as crate::object::This;

        let make_warm_state = || {
            let mut s = Box::<State>::default();
            for slot in 0..8u32 {
                s.set_table(true, slot, 0x1000 + u64::from(slot) * 0x100);
                s.set_constants(true, slot, &[slot, slot + 1, slot + 2, slot + 3], 0);
            }
            for _ in 0..4 {
                s.built_pool.push(Box::new(Built::default()));
            }
            s.clear();
            s
        };

        let mut s_base = make_warm_state();
        let t0 = Instant::now();
        for _ in 0..ITERS {
            s_base.clear();
            s_base.reset(pipe);
        }
        let base_dt = t0.elapsed();
        black_box(&s_base);

        let mut s_opt = make_warm_state();
        let t1 = Instant::now();
        for _ in 0..ITERS {
            s_opt.clear_for_recycle();
            s_opt.reset(pipe);
        }
        let opt_dt = t1.elapsed();
        black_box(&s_opt);

        eprintln!(
            "recycled_clean benchmark ({ITERS} cycles): baseline (2x clear)={:.2} us ({:.1} ns/cycle) | recycled_clean (1x clear)={:.2} us ({:.1} ns/cycle)",
            base_dt.as_secs_f64() * 1e6,
            base_dt.as_secs_f64() * 1e9 / ITERS as f64,
            opt_dt.as_secs_f64() * 1e6,
            opt_dt.as_secs_f64() * 1e9 / ITERS as f64,
        );
    }
}

fn map_hud_scissors_into(
    output: &mut Vec<RECT>,
    source: &[RECT],
    viewport: D3D12_VIEWPORT,
) {
    output.clear();
    output.extend(source.iter().map(|r| RECT {
        left: (viewport.TopLeftX + r.left as f32 * viewport.Width / 3840.0).floor() as i32,
        right: (viewport.TopLeftX + r.right as f32 * viewport.Width / 3840.0).ceil() as i32,
        top: (viewport.TopLeftY + r.top as f32 * viewport.Height / 2160.0).floor() as i32,
        bottom: (viewport.TopLeftY + r.bottom as f32 * viewport.Height / 2160.0).ceil() as i32,
    }));
}

#[cfg(test)]
mod hud_scissors_reuse_tests {
    use super::{map_hud_scissors_into, RECT};
    use windows::Win32::Graphics::Direct3D12::D3D12_VIEWPORT;

    #[test]
    fn reuses_capacity_and_clears_previous_scissors() {
        let source = [RECT { left: 10, top: 20, right: 30, bottom: 40 }];
        let viewport = D3D12_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: 1920.0,
            Height: 1080.0,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let mut output = Vec::new();

        map_hud_scissors_into(&mut output, &source, viewport);
        let capacity = output.capacity();
        assert_eq!(output.len(), 1);
        assert_eq!(
            (output[0].left, output[0].top, output[0].right, output[0].bottom),
            (5, 10, 15, 20)
        );

        map_hud_scissors_into(&mut output, &source, viewport);
        assert_eq!(output.capacity(), capacity);
        map_hud_scissors_into(&mut output, &[], viewport);
        assert!(output.is_empty());
        assert_eq!(output.capacity(), capacity);
    }
}

#[cfg(test)]
mod rt_positions_read_tests {
    /// A dispatch whose shader reads the positions' pool directly (no
    /// structure view for the slot) marks its list as reading ray-tracing
    /// data, as one bound to a structure view does.
    #[test]
    fn binding_the_positions_pool_notes_an_rt_read() {
        let source = include_str!("draw.rs");
        let start = source.find("if crate::rt::is_positions_slot(slot) {").expect("the positions slot");
        let block = &source[start..];
        let block = &block[..block.find("continue;").expect("its end")];
        let pool = block.find("crate::rt::pool()").expect("the pool bound");
        let none = block.find("None =>").expect("the arm with no structure view");
        let read = block.find("list.note_rt_read();").expect("an RT read noted");
        assert!(none < read && read < pool, "noted in the arm that binds the pool");
    }
}

#[cfg(test)]
mod ahead_tests;

#[cfg(test)]
mod picks_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{Picked, Picks, admit_heap_pass_frame};

    fn snap_sorted(picks: &mut Picks<u32>) -> Vec<(u32, u64, u64)> {
        let mut out: Vec<(u32, u64, u64)> =
            picks.published_spans().iter().map(|(s, from, to)| (**s, *from, *to)).collect();
        out.sort_unstable();
        out
    }

    fn expected_from_slots(picks: &Picks<u32>) -> Vec<(u32, u64, u64)> {
        let mut by_id: std::collections::BTreeMap<u32, (u64, u64)> = Default::default();
        for picked in picks.slots.values() {
            if let Some((shadow, from, to)) = &picked.copy {
                by_id
                    .entry(**shadow)
                    .and_modify(|(min_f, max_t)| {
                        *min_f = (*min_f).min(*from);
                        *max_t = (*max_t).max(*to);
                    })
                    .or_insert((*from, *to));
            }
        }
        by_id.into_iter().map(|(id, (f, t))| (id, f, t)).collect()
    }

    #[test]
    fn picks_cached_spans_skip_rebuild_on_unchanged_and_interior_updates() {
        let mut picks = Picks::<u32>::default();
        let a = Arc::new(1u32);
        let b = Arc::new(2u32);

        picks.update(0, Some(Picked { copy: Some((a.clone(), 100, 500)), watch: (100, 500), entry: Some(10) }));
        picks.update(1, Some(Picked { copy: Some((a.clone(), 200, 400)), watch: (200, 400), entry: Some(11) }));
        picks.update(2, Some(Picked { copy: Some((b.clone(), 0, 64)), watch: (0, 64), entry: None }));

        let first = picks.published_spans();
        assert_eq!(snap_sorted(&mut picks), expected_from_slots(&picks));
        assert_eq!(snap_sorted(&mut picks), vec![(1, 100, 500), (2, 0, 64)]);

        // Identical update is a complete no-op and keeps the exact same Arc.
        picks.update(0, Some(Picked { copy: Some((a.clone(), 100, 500)), watch: (100, 500), entry: Some(10) }));
        picks.update(99, None);
        let second = picks.published_spans();
        assert!(Arc::ptr_eq(&first, &second));

        // Interior range change inside [100, 500) does not invalidate the cached snapshot.
        picks.update(1, Some(Picked { copy: Some((a.clone(), 250, 350)), watch: (250, 350), entry: Some(11) }));
        let third = picks.published_spans();
        assert!(Arc::ptr_eq(&first, &third));
        assert_eq!(snap_sorted(&mut picks), expected_from_slots(&picks));

        // Expanding the outer bound invalidates and updates the snapshot.
        picks.update(1, Some(Picked { copy: Some((a.clone(), 50, 600)), watch: (50, 600), entry: Some(11) }));
        let fourth = picks.published_spans();
        assert!(!Arc::ptr_eq(&first, &fourth));
        assert_eq!(snap_sorted(&mut picks), expected_from_slots(&picks));
        assert_eq!(snap_sorted(&mut picks), vec![(1, 50, 600), (2, 0, 64)]);

        // Removing the outer-bound slot shrinks the span back to slot 0's [100, 500).
        picks.update(1, None);
        assert_eq!(snap_sorted(&mut picks), expected_from_slots(&picks));
        assert_eq!(snap_sorted(&mut picks), vec![(1, 100, 500), (2, 0, 64)]);

        // Removing the last slot of copy `b` removes `b` from the snapshot.
        picks.update(2, None);
        assert_eq!(snap_sorted(&mut picks), expected_from_slots(&picks));
        assert_eq!(snap_sorted(&mut picks), vec![(1, 100, 500)]);
        assert_eq!(picks.views, 1);

        // Removing the last remaining slot yields an empty snapshot.
        picks.update(0, None);
        assert_eq!(snap_sorted(&mut picks), Vec::<(u32, u64, u64)>::new());
        assert_eq!(picks.views, 0);
        assert!(picks.by_entry.is_empty());
        assert!(picks.by_watch.is_empty());
    }

    #[test]
    fn picks_cached_spans_match_recomputation_across_churn() {
        let mut picks = Picks::<u32>::default();
        let copies: Vec<Arc<u32>> = (0..8u32).map(Arc::new).collect();
        let mut state: u64 = 0x1234_5678_9abc_def0;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            state >> 32
        };

        for _ in 0..2_000 {
            let slot = (next() % 64) as u32;
            let op = next() % 5;
            let now = if op == 0 {
                None
            } else if op == 1 {
                Some(Picked { copy: None, watch: (0x1000, 0x2000), entry: Some(slot % 16) })
            } else {
                let c = &copies[(next() % copies.len() as u64) as usize];
                let from = (next() % 16) * 64;
                let len = ((next() % 16) + 1) * 64;
                Some(Picked {
                    copy: Some((c.clone(), from, from + len)),
                    watch: (from, from + len),
                    entry: (next() % 2 == 0).then_some(slot % 16),
                })
            };
            picks.update(slot, now);
            assert_eq!(snap_sorted(&mut picks), expected_from_slots(&picks));
        }
    }

    #[test]
    fn heap_spans_switched_off_rebuilds_every_pass_with_the_same_spans() {
        // `LEONIDA_OPT_HEAP_SPANS=0`: an unchanged slot is taken and put
        // back, a fresh snapshot is built each pass, and the spans agree
        // with the cached path's.
        let mut picks = Picks::<u32>::default();
        let a = Arc::new(1u32);
        let same = || Some(Picked { copy: Some((a.clone(), 100, 500)), watch: (100, 500), entry: Some(10) });
        picks.update_with(0, same(), false);
        let first = picks.published_spans_with(false);
        picks.update_with(0, same(), false);
        let second = picks.published_spans_with(false);
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(snap_sorted(&mut picks), vec![(1, 100, 500)]);
        assert_eq!(picks.views, 1);
        assert_eq!(picks.by_entry.len(), 1);
        picks.update_with(0, None, false);
        assert!(picks.published_spans_with(false).is_empty());
        assert_eq!(picks.views, 0);
    }

    #[test]
    fn invalidating_spans_releases_the_cache_reference_but_preserves_active_readers() {
        let mut picks = Picks::<u32>::default();
        let copy = Arc::new(1);
        let weak = Arc::downgrade(&copy);
        picks.update(0, Some(Picked { copy: Some((copy, 10, 20)), watch: (10, 20), entry: None }));

        let reader = picks.published_spans();
        picks.update(0, None);
        assert_eq!(*reader[0].0, 1);
        drop(reader);
        assert_eq!(weak.strong_count(), 0, "the invalidated cache still owns the removed copy");
    }

    #[test]
    fn heap_pass_frame_gate_rejects_out_of_order_and_duplicate_frames() {
        let gate = AtomicU64::new(0);
        let frames = [0u64, 0, 11, 10, 11, 12];
        let admitted: Vec<bool> = frames.iter().map(|&f| admit_heap_pass_frame(&gate, f)).collect();
        assert_eq!(admitted, vec![true, false, true, false, false, true]);
        assert_eq!(gate.load(Ordering::Relaxed), 13);

        assert!(admit_heap_pass_frame(&gate, u64::MAX - 2));
        assert_eq!(gate.load(Ordering::Acquire), u64::MAX - 1);
        assert!(admit_heap_pass_frame(&gate, u64::MAX - 1));
        assert_eq!(gate.load(Ordering::Acquire), u64::MAX);
        assert!(!admit_heap_pass_frame(&gate, u64::MAX));
        assert!(!admit_heap_pass_frame(&gate, 0));
    }

    #[test]
    fn heap_pass_fast_path_and_gate_agree_at_saturation() {
        let gate = AtomicU64::new(0);
        let fast_path = |frame: u64| gate.load(Ordering::Acquire) >= frame.saturating_add(1);

        assert!(!fast_path(u64::MAX - 2));
        assert!(admit_heap_pass_frame(&gate, u64::MAX - 2));
        assert!(fast_path(u64::MAX - 2));

        // Both recorders miss the fast path. By the time the earlier frame
        // acquires the mutex, the later frame has already been admitted.
        assert!(!fast_path(u64::MAX - 1));
        assert!(!fast_path(u64::MAX));
        assert!(admit_heap_pass_frame(&gate, u64::MAX));
        assert!(!admit_heap_pass_frame(&gate, u64::MAX - 1));

        assert!(fast_path(u64::MAX - 2));
        assert!(fast_path(u64::MAX - 1));
        assert!(fast_path(u64::MAX));
    }

    #[test]
    fn picked_same_and_unheard_check_slot_fields() {
        let a1 = Arc::new(1u32);
        let a2 = Arc::new(1u32);
        let base = Picked { copy: Some((a1.clone(), 100, 200)), watch: (0x1000, 0x2000), entry: Some(7) };
        let identical = Picked { copy: Some((a1.clone(), 100, 200)), watch: (0x1000, 0x2000), entry: Some(7) };
        let diff_entry = Picked { copy: Some((a1.clone(), 100, 200)), watch: (0x1000, 0x2000), entry: Some(8) };
        let diff_watch = Picked { copy: Some((a1.clone(), 100, 200)), watch: (0x1000, 0x3000), entry: Some(7) };
        let diff_arc = Picked { copy: Some((a2, 100, 200)), watch: (0x1000, 0x2000), entry: Some(7) };
        let diff_range = Picked { copy: Some((a1.clone(), 100, 256)), watch: (0x1000, 0x2000), entry: Some(7) };
        let no_copy = Picked { copy: None, watch: (0x1000, 0x2000), entry: Some(7) };

        assert!(base.same(&identical));
        assert!(!base.same(&diff_entry));
        assert!(!base.same(&diff_watch));
        assert!(!base.same(&diff_arc));
        assert!(!base.same(&diff_range));
        assert!(!base.same(&no_copy));

        let mut picks = Picks::<u32>::default();
        picks.update(3, Some(base));

        #[cfg(feature = "diagnostics")]
        {
            assert_eq!(Picks::unheard(picks.slots.get(&3), true, Some(&identical)), None);
            assert_eq!(Picks::unheard(picks.slots.get(&3), true, Some(&diff_arc)), Some(3));
            assert_eq!(Picks::unheard(picks.slots.get(&3), true, Some(&diff_range)), Some(4));
            assert_eq!(Picks::unheard(picks.slots.get(&3), true, Some(&no_copy)), Some(1));
            assert_eq!(Picks::unheard(picks.slots.get(&3), false, None), Some(0));
            assert_eq!(Picks::unheard(None, true, Some(&identical)), Some(2));
        }

        let snap = picks.published_spans();
        picks.update(3, Some(identical));
        assert!(Arc::ptr_eq(&snap, &picks.published_spans()));
        picks.update(3, Some(diff_entry));
        assert!(!picks.by_entry.contains_key(&7));
        assert!(picks.by_entry[&8].iter().eq([3]));
        let snap = picks.published_spans();
        picks.update(3, Some(diff_range));
        assert!(!Arc::ptr_eq(&snap, &picks.published_spans()));
    }

    /// The pass's own books while the title streams: 1,300 slots a pass, all
    /// over 80,000, each under another view of a range of its own, as driving.
    /// `cargo test --release -p leonida-gpu --lib bench_the_books_of_a_driving_pass -- --ignored --nocapture`
    #[ignore = "microbenchmark"]
    #[test]
    fn bench_the_books_of_a_driving_pass() {
        const SLOTS: u32 = 80_000;
        const COPIES: usize = 6_400;
        const PASSES: usize = 400;
        const WRITTEN: usize = 1_300;
        let copies: Vec<Arc<u32>> = (0..COPIES as u32).map(Arc::new).collect();
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state >> 8
        };
        let mut entry = 0u32;
        let mut picked = |n: u64| {
            let copy = (n % COPIES as u64) as usize;
            let from = (copy as u64) << 20 | (n >> 32) % 512 * 256;
            entry += 1;
            Picked { copy: Some((copies[copy].clone(), from, from + 1024)), watch: (from, from + 1024), entry: Some(entry) }
        };
        let mut picks = Picks::<u32>::default();
        picks.early.watched = Some(Default::default());
        for slot in 0..SLOTS {
            picks.update(slot, Some(picked(next())));
        }
        let mut times: Vec<f64> = (0..PASSES)
            .map(|_| {
                let written: Vec<(u32, Picked<u32>)> =
                    (0..WRITTEN).map(|_| ((next() % u64::from(SLOTS)) as u32, picked(next()))).collect();
                let began = std::time::Instant::now();
                for (slot, now) in written {
                    picks.update(slot, Some(now));
                }
                began.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let median = times[PASSES / 2];
        println!("books of a driving pass: {median:.3} ms for {WRITTEN} slots, {:.0} ns a slot", median * 1e6 / WRITTEN as f64);
        assert_eq!(picks.slots.len(), SLOTS as usize);
    }

    #[ignore = "microbenchmark"]
    #[test]
    fn bench_published_spans_vs_rebuild() {
        const SLOTS: u32 = 80_000;
        const COPIES: usize = 6_400;
        const PASSES: usize = 100;
        const UNCHANGED_UPDATES: usize = 1_000;

        let copies: Vec<Arc<u32>> = (0..COPIES as u32).map(Arc::new).collect();
        let mut picks = Picks::<u32>::default();
        for slot in 0..SLOTS {
            let copy_idx = (slot as usize) % COPIES;
            let slot_in_copy = u64::from(slot / COPIES as u32);
            let from = slot_in_copy * 256;
            let to = from + 1024;
            let watch_base = (copy_idx as u64) * 0x1_0000;
            picks.update(
                slot,
                Some(Picked {
                    copy: Some((copies[copy_idx].clone(), from, to)),
                    watch: (watch_base, watch_base + 0x1_0000),
                    entry: Some(slot),
                }),
            );
        }
        let _ = picks.published_spans();

        let start_naive = std::time::Instant::now();
        for _ in 0..PASSES {
            let rebuilt: Vec<(Arc<u32>, u64, u64)> = picks
                .spans
                .values()
                .filter_map(|span| Some((span.shadow.clone(), *span.from.keys().next()?, *span.to.keys().next_back()?)))
                .collect();
            std::hint::black_box(&rebuilt);
        }
        let naive_spans_us = start_naive.elapsed().as_secs_f64() * 1e6 / PASSES as f64;

        let start_cached = std::time::Instant::now();
        for _ in 0..PASSES {
            let cached = picks.published_spans();
            std::hint::black_box(&cached);
        }
        let cached_spans_us = start_cached.elapsed().as_secs_f64() * 1e6 / PASSES as f64;

        let start_take_put = std::time::Instant::now();
        for _ in 0..PASSES {
            for slot in 0..UNCHANGED_UPDATES as u32 {
                let copy_idx = (slot as usize) % COPIES;
                let slot_in_copy = u64::from(slot / COPIES as u32);
                let from = slot_in_copy * 256;
                let to = from + 1024;
                let watch_base = (copy_idx as u64) * 0x1_0000;
                picks.take(slot);
                picks.put(
                    slot,
                    Picked {
                        copy: Some((copies[copy_idx].clone(), from, to)),
                        watch: (watch_base, watch_base + 0x1_0000),
                        entry: Some(slot),
                    },
                );
            }
        }
        let take_put_us = start_take_put.elapsed().as_secs_f64() * 1e6 / PASSES as f64;

        let before_snap = picks.published_spans();
        let start_update_noop = std::time::Instant::now();
        for _ in 0..PASSES {
            for slot in 0..UNCHANGED_UPDATES as u32 {
                let copy_idx = (slot as usize) % COPIES;
                let slot_in_copy = u64::from(slot / COPIES as u32);
                let from = slot_in_copy * 256;
                let to = from + 1024;
                let watch_base = (copy_idx as u64) * 0x1_0000;
                picks.update(
                    slot,
                    Some(Picked {
                        copy: Some((copies[copy_idx].clone(), from, to)),
                        watch: (watch_base, watch_base + 0x1_0000),
                        entry: Some(slot),
                    }),
                );
            }
        }
        let update_noop_us = start_update_noop.elapsed().as_secs_f64() * 1e6 / PASSES as f64;
        assert!(Arc::ptr_eq(&before_snap, &picks.published_spans()));

        println!(
            "bench_published_spans_vs_rebuild (80k slots, 6.4k copies, {PASSES} passes): naive_spans={naive_spans_us:.2} us/pass, cached_spans={cached_spans_us:.2} us/pass, take_put_1k={take_put_us:.2} us/pass, update_noop_1k={update_noop_us:.2} us/pass"
        );
    }
}

#[cfg(test)]
mod single_stands_tests {
    use super::{State, View};

    /// A shader view of the texture at `address`, a mip handle or memory.
    fn view(address: u64) -> View {
        let mut desc = [0; 16];
        (desc[10], desc[11]) = (address as u32, (address >> 32) as u32);
        View::Placed(false, [3; 14], desc)
    }

    #[test]
    fn a_change_of_its_texture_alone_ends_a_view_at_a_slot_of_the_list_s_own() {
        use crate::descriptor::stage::{changed, seq};
        let handle = crate::mips::HANDLE | (1 << 24) | 0x5E_0017;
        let mut state = State::default();
        // (One the list has no count for stands, as before.)
        assert!(state.single_stands((7, 18), &view(handle)));
        state.single_stamps.insert((7, 18), seq());
        assert!(state.single_stands((7, 18), &view(handle)));
        // Another handle's levels change: it stands, under the count now.
        changed(handle + 1, handle + 2);
        assert!(state.single_stands((7, 18), &view(handle)));
        changed(handle, handle + 1);
        assert!(!state.single_stands((7, 18), &view(handle)));
        assert!(!state.single_stands((7, 18), &view(handle)), "until it is made again");
        // Made again: it stands. Another heap's slot of that number is another's.
        state.single_stamps.insert((7, 18), seq());
        assert!(state.single_stands((7, 18), &view(handle)));
        assert!(state.single_stands((9, 18), &view(handle)));
    }
}

#[cfg(test)]
mod single_pair_tests {
    /// With constants read through constant buffer views (`LEONIDA_CONSTANTS_CBV` bit 1), the
    /// shader reads a table entry the layout names as constants through the constant buffer
    /// view in the slot behind its single (`leonida_shader::emit`, `table_constants`). Only a
    /// constant view's own arm and `null_constants` write their own view there: a single
    /// handed out for anything else (a refused view, another view's record) must not show
    /// what an earlier list left in that slot. So `State::single` makes the slot behind every
    /// single it hands out a null constant buffer view, and singles are taken nowhere else.
    #[test]
    fn every_single_handed_out_has_a_null_constant_view_behind_it() {
        let whole = include_str!("draw.rs").replace("\r\n", "\n");
        let source = &whole[..whole.find("mod single_pair_tests").expect("this module")];
        let start = source.find("    fn single(&mut self, heap_key: usize").expect("State::single");
        let body = &source[start..];
        let body = &body[..body.find("\n    }\n").expect("its end")];
        let taken = body.find("let index = self.take_single(heap_key, host)?;").expect("the single taken");
        let null = body
            .find("if leonida_shader::emit::constants_cbv_views() {\n            host.null_constants_at(index + 1);\n        }")
            .expect("the slot behind it made a null constant view where singles go in pairs");
        assert!(taken < null, "the null view written once the single is taken");
        assert!(body.trim_end().ends_with("Some(index)"), "then the single handed out");
        assert!(!body.contains("return"), "no other way out of State::single");
        assert_eq!(source.matches("self.take_single(").count(), 1, "singles taken only through State::single");
        assert_eq!(source.matches("take_single(").count(), 2, "take_single: its definition and that one call");
        let take = source.find("    fn take_single(&mut self, heap_key: usize").expect("take_single");
        let take_end = take + source[take..].find("\n    }\n").expect("its end");
        assert_eq!(source.matches("self.singles.1.pop()").count(), 1, "one place pops a single");
        let pop = source.find("self.singles.1.pop()").expect("the pop");
        assert!(take < pop && pop < take_end, "the pop is take_single's");
    }
}

#[cfg(test)]
mod record_tests {
    use super::*;

    #[test]
    fn records_eq_nonzero_requires_every_bit_and_rejects_null() {
        assert!(!records_eq_nonzero(&[0; 4], &[0; 4]));
        for i in 0..4 {
            for bit in 0..64 {
                let mut a = [0; 4];
                a[i] = 1 << bit;
                assert!(records_eq_nonzero(&a, &a));
                assert!(!records_eq_nonzero(&a, &[0; 4]));
                let mut b = a;
                b[(i + 1) % 4] = 1;
                assert!(!records_eq_nonzero(&a, &b));
            }
        }
    }

    #[test]
    fn captured_records_follow_the_entries_and_end_with_the_heap() {
        #[repr(align(32))]
        struct Table([[u64; 4]; 4]);
        let slots = Table(std::array::from_fn(|i| [i as u64 + 1; 4]));
        let table = slots.0.as_ptr() as u64;
        let entry = |k: u32| k | crate::tablefill::CBV << crate::tablefill::CLASS_SHIFT;
        let mut out = vec![[9; 4]; 7];
        capture_records(table, 4, &[entry(3), entry(0), entry(3)], &mut out);
        assert_eq!(out, [[4; 4], [1; 4], [4; 4]]);
        // Slot 3 is past the heap's end: never read.
        capture_records(table, 3, &[entry(3), entry(2)], &mut out);
        assert_eq!(out, [[0; 4], [3; 4]]);
        let slot = Slot { handle: 0, words: Some([0; 4]) };
        assert!(slot.staged().is_none() && slot.view().is_none());
    }
}
