//! The title's statements that a range of its graphics heap is written, heard for the fed heap
//! (`LEONIDA_HEAP_FEED=1`, off by default; `leonida_gpu::heap_feed`).
//!
//! The fed heap keeps the title's graphics heap as one buffer in the card's memory and copies up only what the
//! title says it wrote. `xmem_cache_writeback_range` (`crate::heapevents`) is one such statement; the others are
//! the functions below, each reached by direct calls, a function pointer or a jump to its entry and never inlined,
//! so a detour at the entry sees every call:
//! - `frameheap_flip()`: each frame heap moves to its next buffer; at its entry the ending frame's bases and
//!   cursors still stand (what the write-back job did not cover is final there).
//! - `frame_gpuqueue_enqueue_lists`, `frame_gpuqueue_enqueue_batch`, `frame_gpuqueue_discard_batch_items_q`: the
//!   graphics and compute queues' enqueues and the discard of a batch never run; the transient pages on the
//!   batch's freed chains are final (or go back unread).
//! - `gctx_kick_q`, `cctx_kick_async_q`, `gctx_end_phase_submit`: a context's enqueue that keeps its transient page.
//! - `gbuf_material_cb_instances_create_q`, `gbuf_material_set_cb_param_q`, `gbuf_material_copy_param_q`,
//!   `gbuf_material_set_texture_index_q`, `gbuf_material_rebuild_texture_indices_q`: the writers of material
//!   constants (final at their return); `gbuf_material_bind_instances_q`: a material bound for a draw.
//! - `gpupool_record48_rebuild_q`: a record of the record pool written.
//! - `drawpacket_build`: a draw record written in frame heap 1.
//! - `frameheap_view_finish_fill_items`: a view's instance lists filled in frame heap 5.
//!
//! This step only places the detours and tells the GPU layer each call ([`set_sink`]), which counts them: each
//! detour runs the title's function as it was, with every argument it was given. Nothing is fed yet.
//!
//! The build's hash and every entry's hash are compared before anything is written; for any other build, or with
//! the switch off, nothing is placed. A detour placed while another is refused still only counts: the layer is told
//! that all are in ([`set_sink`]'s `hooked`) only when every one is.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

mod ranges;

use crate::detour::EntryHash;

/// `LEONIDA_HEAP_FEED=1`: the title's graphics heap is fed from its own announcements (the layer's switch is the
/// same).
pub const HEAP_FEED_ENV: &str = "LEONIDA_HEAP_FEED";

/// Whether the switch asks for the detours.
pub fn asked() -> bool {
    std::env::var_os(HEAP_FEED_ENV).is_some_and(|v| v != "0")
}

/// The functions heard, in [`HOOKS`]' order (the layer counts by these numbers; `WRITE_BACK` is
/// `crate::heapevents`' detour).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Hook {
    Flip,
    EnqueueLists,
    EnqueueBatch,
    DiscardBatch,
    Kick,
    KickAsync,
    EndPhaseSubmit,
    MaterialCreate,
    MaterialSetParam,
    MaterialCopyParam,
    MaterialSetTexture,
    MaterialRebuildTextures,
    MaterialBind,
    RecordRebuild,
    DrawpacketBuild,
    ViewFinish,
    /// `xmem_cache_writeback_range`, detoured by `crate::heapevents`.
    WriteBack,
}

/// How many [`Hook`]s there are, the write-back's included.
pub const HOOKS_HEARD: usize = Hook::WriteBack as usize + 1;

/// The names of the [`Hook`]s, by number, for the layer's line.
pub const HOOK_NAMES: [&str; HOOKS_HEARD] = [
    "frameheap_flip",
    "frame_gpuqueue_enqueue_lists",
    "frame_gpuqueue_enqueue_batch",
    "frame_gpuqueue_discard_batch_items_q",
    "gctx_kick_q",
    "cctx_kick_async_q",
    "gctx_end_phase_submit",
    "gbuf_material_cb_instances_create_q",
    "gbuf_material_set_cb_param_q",
    "gbuf_material_copy_param_q",
    "gbuf_material_set_texture_index_q",
    "gbuf_material_rebuild_texture_indices_q",
    "gbuf_material_bind_instances_q",
    "gpupool_record48_rebuild_q",
    "drawpacket_build",
    "frameheap_view_finish_fill_items",
    "xmem_cache_writeback_range",
];

/// A function of the build: its offset, its first whole instructions (displaced by the detour) known by their length
/// and hash, the offsets in them of RIP-relative displacements, and the detour put in its place.
struct Function {
    hook: Hook,
    rva: usize,
    entry: EntryHash,
    rip_relative: &'static [usize],
    detour: usize,
}

/// The entries' hashes, by prologue (the same first instructions open several functions).
mod prologue {
    /// `movzx eax, byte [rip + disp32]` (a buffer index): the flip's, its displacement included.
    pub(super) const FLIP: [u8; 16] = [0x18, 0x71, 0xc9, 0x7b, 0xb9, 0xa6, 0xe9, 0x0b, 0xcc, 0x05, 0x4f, 0x94, 0x54, 0x89, 0x3b, 0x69];
    /// `push r15; push r14; push r13` (six bytes).
    pub(super) const R15_R14_R13: [u8; 16] = [0x3d, 0x55, 0xbb, 0xea, 0xa9, 0x1b, 0x99, 0xfa, 0x1f, 0x77, 0xdc, 0x37, 0x60, 0xe1, 0x63, 0x41];
    /// `push r15; push r14; push r12` (six bytes).
    pub(super) const R15_R14_R12: [u8; 16] = [0x63, 0xb3, 0x7a, 0x95, 0xc5, 0xb1, 0x7c, 0x7e, 0x2f, 0x2f, 0x46, 0x75, 0x28, 0x25, 0xe4, 0xc2];
    /// `push r15; push r14; push rsi` (five bytes).
    pub(super) const R15_R14_RSI: [u8; 16] = [0xd3, 0x05, 0x49, 0x88, 0x05, 0x78, 0x27, 0x11, 0x27, 0x89, 0x26, 0x2b, 0x7a, 0x10, 0xbc, 0x61];
    /// `push rsi; push rbx; sub rsp, 28h` (six bytes).
    pub(super) const RSI_RBX_SUB28: [u8; 16] = [0x63, 0xc1, 0x5a, 0xb8, 0xa1, 0xf1, 0x15, 0x81, 0x48, 0x2a, 0xbf, 0xd4, 0x42, 0xc0, 0xe4, 0xbc];
    /// `push rbp; push r15; push r14` (five bytes).
    pub(super) const RBP_R15_R14: [u8; 16] = [0xd7, 0x30, 0x88, 0xff, 0x30, 0xd5, 0x69, 0x04, 0x93, 0x58, 0x91, 0xd3, 0xe7, 0x7b, 0xf3, 0x2c];
    /// `push r14; push rsi; push rdi; push rbx` (five bytes).
    pub(super) const R14_RSI_RDI_RBX: [u8; 16] = [0x5f, 0xd4, 0x75, 0x45, 0x1c, 0x47, 0xf0, 0xc5, 0xac, 0xf3, 0xfc, 0x56, 0x59, 0x25, 0x64, 0x78];
}

const fn entry(len: usize, hash: [u8; 16]) -> EntryHash {
    EntryHash { len, hash }
}

/// The 1.0.2.1 image's functions, in [`Hook`] order (the write-back aside).
fn functions() -> [Function; Hook::WriteBack as usize] {
    use prologue::*;
    let f = |hook: Hook, rva: usize, entry: EntryHash, rip_relative: &'static [usize], detour: usize| Function {
        hook,
        rva,
        entry,
        rip_relative,
        detour,
    };
    [
        f(Hook::Flip, 0x267_84B0, entry(7, FLIP), &[3], flip as *const () as usize),
        f(Hook::EnqueueLists, 0x2A_42D0, entry(6, R15_R14_R13), &[], enqueue_lists as *const () as usize),
        f(Hook::EnqueueBatch, 0x60_7530, entry(6, R15_R14_R13), &[], enqueue_batch as *const () as usize),
        f(Hook::DiscardBatch, 0x1F_6130, entry(6, R15_R14_R13), &[], discard_batch as *const () as usize),
        f(Hook::Kick, 0x5_7300, entry(5, R15_R14_RSI), &[], kick as *const () as usize),
        f(Hook::KickAsync, 0x9_4460, entry(5, R15_R14_RSI), &[], kick_async as *const () as usize),
        f(Hook::EndPhaseSubmit, 0x6_0780, entry(6, RSI_RBX_SUB28), &[], end_phase_submit as *const () as usize),
        f(Hook::MaterialCreate, 0x4F9_66A0, entry(6, R15_R14_R13), &[], material_create as *const () as usize),
        f(Hook::MaterialSetParam, 0x4F9_6890, entry(6, R15_R14_R13), &[], material_set_param as *const () as usize),
        f(Hook::MaterialCopyParam, 0x128_08C0, entry(6, R15_R14_R12), &[], material_copy_param as *const () as usize),
        f(Hook::MaterialSetTexture, 0x4F6_69B0, entry(6, R15_R14_R12), &[], material_set_texture as *const () as usize),
        f(Hook::MaterialRebuildTextures, 0x249_A790, entry(5, RBP_R15_R14), &[], material_rebuild as *const () as usize),
        f(Hook::MaterialBind, 0x4DA_8BD0, entry(6, R15_R14_R13), &[], material_bind as *const () as usize),
        f(Hook::RecordRebuild, 0x4F3_F640, entry(5, R14_RSI_RDI_RBX), &[], record_rebuild as *const () as usize),
        f(Hook::DrawpacketBuild, 0x35A_3B80, entry(6, R15_R14_R13), &[], drawpacket_build as *const () as usize),
        f(Hook::ViewFinish, 0x3_1890, entry(6, R15_R14_R13), &[], view_finish as *const () as usize),
    ]
}

/// What the layer is told, by the detours (title threads: each entry is quick, takes no lock held across a wait).
#[derive(Clone, Copy)]
pub struct Sinks {
    /// A call of hook number `n` (counts).
    pub heard: fn(usize),
    /// Every detour is in.
    pub hooked: fn(),
    /// Whether the heap is fed now: without, the detours only count (and keep their marks).
    pub feeding: fn() -> bool,
    /// Title memory `[address, address + len)` of the graphics heap is final, for the reason [`Event`] number.
    pub written: fn(u64, u64, usize),
    /// The ranges `[start, end)` only the card writes from now on (frame heap 4's buffers): never fed.
    pub cards_own: fn(&[(u64, u64)]),
    /// The frame heaps flipped; the transient pool is `[start, end)` (0, 0: not made yet).
    pub flipped: fn(u64, u64),
}

/// Why a range is final (the layer counts by these numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Event {
    /// A cache write-back of cached heap memory.
    WriteBack,
    /// What frame heaps 1 to 3 allocated after their write-back job, at the flip.
    Flip,
    /// A transient page released with its batch.
    TransientRelease,
    /// A kept transient page at a kick, from its cursor up.
    TransientKick,
    /// A transient page its context left and still holds, at the enqueue of lists that read it.
    TransientRetired,
    /// Material constants or a material's texture-index table.
    Material,
    /// A record of the record pool.
    RecordPool,
    /// A draw record of frame heap 1.
    DrawRecord,
    /// The instance lists a view's finish job fills (frame heap 5).
    InstanceLists,
}

/// How many [`Event`]s there are.
pub const EVENTS: usize = Event::InstanceLists as usize + 1;

static SINKS: OnceLock<Sinks> = OnceLock::new();
/// Every detour is placed (the write-back's included).
static PLACED: AtomicBool = AtomicBool::new(false);
/// The functions as they were, by [`Hook`] number (the write-back's slot unused: `crate::heapevents` holds it).
static AS_WAS: [AtomicUsize; HOOKS_HEARD] = [const { AtomicUsize::new(0) }; HOOKS_HEARD];
/// The image's base, for the title's globals the detours read.
static IMAGE: AtomicUsize = AtomicUsize::new(0);

/// Gives the layer's entries (once; `hooked` is told at once if every detour is in already).
pub fn set_sinks(sinks: Sinks) {
    if SINKS.set(sinks).is_ok() && PLACED.load(Ordering::Acquire) {
        (sinks.hooked)();
    }
}

/// Whether every detour is placed.
pub fn placed() -> bool {
    PLACED.load(Ordering::Acquire)
}

fn now_placed() {
    PLACED.store(true, Ordering::Release);
    if let Some(s) = SINKS.get() {
        (s.hooked)();
    }
}

/// Tells the layer a call of `hook`; the sinks if the heap is fed now.
fn heard(hook: Hook) -> Option<&'static Sinks> {
    let s = SINKS.get()?;
    (s.heard)(hook as usize);
    (s.feeding)().then_some(s)
}

/// Tells the layer `[address, address + len)` final for `event` (nothing for an empty range).
pub(crate) fn written(s: &Sinks, address: usize, len: usize, event: Event) {
    if address != 0 && len != 0 {
        (s.written)(address as u64, len as u64, event as usize);
    }
}

/// The image's base, 0 before the detours are placed.
fn image() -> usize {
    IMAGE.load(Ordering::Acquire)
}

/// The function as it was for `hook`, of type `F`.
///
/// # Safety
/// The detour of `hook` is placed (its slot holds the function as it was), and `F` is its signature.
unsafe fn as_was<F: Copy>(hook: Hook) -> F {
    let at = AS_WAS[hook as usize].load(Ordering::Acquire);
    // SAFETY: by the contract, a function pointer of type `F`.
    unsafe { std::mem::transmute_copy(&at) }
}

type Fn4 = extern "system" fn(usize, usize, usize, usize) -> u64;

/// In place of `xmem_cache_writeback_range(address, len)` (called by `crate::heapevents`' detour, before the
/// function): the range is final.
pub(crate) fn written_back(address: usize, len: usize) {
    if let Some(s) = heard(Hook::WriteBack) {
        ranges::written_back(s, image(), address, len);
    }
}

/// In place of `frameheap_flip()`.
extern "system" fn flip(a: usize, b: usize, c: usize, d: usize) -> u64 {
    if let Some(s) = heard(Hook::Flip) {
        // SAFETY: the image's globals; the flip runs with the render thread idle, the ending frame's bases and
        // cursors standing.
        unsafe { ranges::flipping(s, image()) };
    }
    // SAFETY: placed with its slot filled; no arguments (the registers passed on as they came).
    let original = unsafe { as_was::<Fn4>(Hook::Flip) };
    original(a, b, c, d)
}

/// In place of `frame_gpuqueue_enqueue_lists(batch, b, c)`.
extern "system" fn enqueue_lists(batch: usize, b: usize, c: usize, d: usize) -> u64 {
    let keeping = ranges::keeping_take();
    if let Some(s) = heard(Hook::EnqueueLists) {
        // SAFETY: the batch the title passed, alive for this call; the keep-enqueue this call is nested in, on
        // this thread.
        unsafe { ranges::enqueueing_lists(s, image(), batch, keeping) };
    }
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::EnqueueLists) };
    original(batch, b, c, d)
}

/// In place of `frame_gpuqueue_enqueue_batch(queue, batch, c)`.
extern "system" fn enqueue_batch(queue: usize, batch: usize, c: usize, d: usize) -> u64 {
    if let Some(s) = heard(Hook::EnqueueBatch) {
        // SAFETY: the batch the title passed, alive for this call.
        unsafe { ranges::release_freed(s, image(), batch) };
    }
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::EnqueueBatch) };
    original(queue, batch, c, d)
}

/// In place of `frame_gpuqueue_discard_batch_items_q(queue, batch)`.
extern "system" fn discard_batch(queue: usize, batch: usize, c: usize, d: usize) -> u64 {
    if let Some(_s) = heard(Hook::DiscardBatch) {
        // SAFETY: the batch the title passed, alive for this call.
        unsafe { ranges::discarding(image(), batch) };
    }
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::DiscardBatch) };
    original(queue, batch, c, d)
}

/// In place of `gctx_kick_q(cmdbuf, &token, ctx)`.
extern "system" fn kick(cmdbuf: usize, token: usize, ctx: usize, d: usize) -> u64 {
    // SAFETY: the context's page state the title passed, alive for this call.
    let _note = heard(Hook::Kick).map(|_| unsafe { ranges::keep_note(cmdbuf, ranges::Seen::KickBelowTrim) });
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::Kick) };
    original(cmdbuf, token, ctx, d)
}

/// In place of `gctx_end_phase_submit(ctx)`.
extern "system" fn end_phase_submit(ctx: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: the context the title passed, alive for this call.
    let _note = heard(Hook::EndPhaseSubmit).and_then(|_| unsafe { ranges::end_phase_note(ctx) });
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::EndPhaseSubmit) };
    original(ctx, b, c, d)
}

/// In place of `cctx_kick_async_q(cmdbuf, &token, cctx)`.
extern "system" fn kick_async(cmdbuf: usize, token: usize, cctx: usize, d: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::KickAsync) };
    let Some(s) = heard(Hook::KickAsync) else { return original(cmdbuf, token, cctx, d) };
    // SAFETY: the context's page state the title passed, alive for this call and after it.
    unsafe { ranges::kicking_async(s, image(), cmdbuf, || original(cmdbuf, token, cctx, d)) }
}

/// In place of `gbuf_material_cb_instances_create_q(material)`: every block and the table, after the function.
extern "system" fn material_create(material: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let result = unsafe { as_was::<Fn4>(Hook::MaterialCreate) }(material, b, c, d);
    if let Some(s) = heard(Hook::MaterialCreate) {
        // SAFETY: the material the title passed, alive at the return.
        unsafe { ranges::material_written(s, material, true, true) };
    }
    result
}

/// In place of `gbuf_material_set_cb_param_q(material, param, source, size)`: the parameter's block after the
/// function; a setter in flight meanwhile.
extern "system" fn material_set_param(material: usize, param: usize, source: usize, size: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::MaterialSetParam) };
    let Some(s) = heard(Hook::MaterialSetParam) else { return original(material, param, source, size) };
    let _setting = ranges::Setting::new(material);
    let result = original(material, param, source, size);
    // SAFETY: the material the title passed, alive at the return.
    unsafe { ranges::param_written(s, material, param & 0xff, false) };
    result
}

/// In place of `gbuf_material_copy_param_q(material, param, source, source_param)`: a constant parameter's block
/// after the function.
extern "system" fn material_copy_param(material: usize, param: usize, source: usize, source_param: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let result = unsafe { as_was::<Fn4>(Hook::MaterialCopyParam) }(material, param, source, source_param);
    if let Some(s) = heard(Hook::MaterialCopyParam) {
        // SAFETY: the material the title passed, alive at the return.
        unsafe { ranges::param_written(s, material, param & 0xff, true) };
    }
    result
}

/// In place of `gbuf_material_set_texture_index_q(material, slot)`: the table after the function; a setter in
/// flight meanwhile.
extern "system" fn material_set_texture(material: usize, slot: usize, c: usize, d: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::MaterialSetTexture) };
    let Some(s) = heard(Hook::MaterialSetTexture) else { return original(material, slot, c, d) };
    let _setting = ranges::Setting::new(material);
    let result = original(material, slot, c, d);
    // SAFETY: the material the title passed, alive at the return.
    unsafe { ranges::material_written(s, material, false, true) };
    result
}

/// In place of `gbuf_material_rebuild_texture_indices_q(material)`: the table after the function; a setter in
/// flight meanwhile.
extern "system" fn material_rebuild(material: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::MaterialRebuildTextures) };
    let Some(s) = heard(Hook::MaterialRebuildTextures) else { return original(material, b, c, d) };
    let _setting = ranges::Setting::new(material);
    let result = original(material, b, c, d);
    // SAFETY: the material the title passed, alive at the return.
    unsafe { ranges::material_written(s, material, false, true) };
    result
}

/// In place of `gbuf_material_bind_instances_q(material, ctx, descriptor)`: what it binds for the first time since
/// it was written goes first; then the function; then the wait for a setter of the material in flight.
extern "system" fn material_bind(material: usize, ctx: usize, descriptor: usize, d: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::MaterialBind) };
    let Some(s) = heard(Hook::MaterialBind) else { return original(material, ctx, descriptor, d) };
    // SAFETY: the material and the descriptor the title passed, alive for this call.
    unsafe { ranges::binding(s, material, descriptor) };
    let result = original(material, ctx, descriptor, d);
    ranges::bound(material);
    result
}

/// In place of `gpupool_record48_rebuild_q(set)`: the record it wrote, by the index it returns.
extern "system" fn record_rebuild(set: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let original = unsafe { as_was::<Fn4>(Hook::RecordRebuild) };
    let Some(s) = heard(Hook::RecordRebuild) else { return original(set, b, c, d) };
    // SAFETY: the set the title passed, alive for this call.
    let writes = unsafe { ranges::record_writes(set) };
    let result = original(set, b, c, d);
    if writes {
        // SAFETY: the image's globals.
        unsafe { ranges::record_written(s, image(), result) };
    }
    result
}

/// In place of `drawpacket_build(item, model, u8, u32, u8)`: its fifth argument is on the stack, passed on whole;
/// the item's draw record after the function.
extern "system" fn drawpacket_build(item: usize, model: usize, a: usize, b: usize, e: usize) -> u64 {
    // SAFETY: placed with its slot filled; five arguments.
    let original: extern "system" fn(usize, usize, usize, usize, usize) -> u64 = unsafe { as_was(Hook::DrawpacketBuild) };
    let result = original(item, model, a, b, e);
    if let Some(s) = heard(Hook::DrawpacketBuild) {
        // SAFETY: the item the title passed, alive at the return (its caller uses it after).
        unsafe { ranges::draw_record_written(s, item) };
    }
    result
}

/// In place of `frameheap_view_finish_fill_items(vis)`: the instance lists it filled, after the function.
extern "system" fn view_finish(vis: usize, b: usize, c: usize, d: usize) -> u64 {
    // SAFETY: placed with its slot filled.
    let result = unsafe { as_was::<Fn4>(Hook::ViewFinish) }(vis, b, c, d);
    if let Some(s) = heard(Hook::ViewFinish) {
        // SAFETY: the view the title passed, alive at the return; the image's globals.
        unsafe { ranges::view_finished(s, image(), vis) };
    }
    result
}

/// Places every detour for the image mapped at `base` whose original BLAKE3 is `hash`, when the switch asks and the
/// build is 1.0.2.1; the write-back's is `crate::heapevents`' (`write_back_placed`: whether it is in). Returns
/// whether all are placed.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash, write_back_placed: bool) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{HEAP_FEED_ENV}: not the 1.0.2.1 executable; the graphics heap is not fed");
        return false;
    }
    IMAGE.store(base, Ordering::Release);
    let functions = functions();
    // Every entry is compared (by hash) before anything is written: "nothing placed" is then true.
    let mut entries = Vec::with_capacity(functions.len());
    for f in &functions {
        // SAFETY: the function's first bytes, in the image mapped at `base`.
        let Some(bytes) = (unsafe { crate::detour::entry_bytes(base + f.rva, &f.entry) }) else {
            tracing::warn!(
                what = HOOK_NAMES[f.hook as usize],
                rva = format_args!("{:#x}", f.rva),
                "{HEAP_FEED_ENV}: the bytes are not the expected ones; nothing is hooked, the graphics heap is not fed"
            );
            return false;
        };
        entries.push(bytes);
    }
    for (f, entry) in functions.iter().zip(&entries) {
        // SAFETY: the table is for this image (its hash), mapped at `base`; the entry's bytes are compared by
        // `detour` before it writes; no title code runs yet.
        if let Err(e) = unsafe { crate::detour::detour(base + f.rva, entry, f.rip_relative, f.detour, &AS_WAS[f.hook as usize]) } {
            tracing::warn!(
                what = HOOK_NAMES[f.hook as usize],
                rva = format_args!("{:#x}", f.rva),
                "{HEAP_FEED_ENV}: hook not placed: {e}; the graphics heap is not fed"
            );
            // The detours placed before still run their functions as they were and only count.
            return false;
        }
    }
    if !write_back_placed {
        tracing::warn!("{HEAP_FEED_ENV}: xmem_cache_writeback_range is not heard; the graphics heap is not fed");
        return false;
    }
    now_placed();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn the_table_is_in_hook_order_with_whole_prologues() {
        let functions = functions();
        for (i, f) in functions.iter().enumerate() {
            assert_eq!(f.hook as usize, i, "{}", HOOK_NAMES[i]);
            assert!((5..=15).contains(&f.entry.len), "{}", HOOK_NAMES[i]);
            assert!(f.rip_relative.iter().all(|&at| at + 4 <= f.entry.len), "{}", HOOK_NAMES[i]);
        }
        // No function twice.
        let mut rvas: Vec<usize> = functions.iter().map(|f| f.rva).collect();
        rvas.sort_unstable();
        rvas.dedup();
        assert_eq!(rvas.len(), functions.len());
        assert_eq!(HOOK_NAMES[Hook::WriteBack as usize], "xmem_cache_writeback_range");
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        // SAFETY: the switch is off in tests or the hash is refused first; nothing is read or written.
        assert!(!unsafe { place(0x1000, &blake3::hash(b"another build"), true) });
        assert!(!placed());
    }

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    extern "system" fn original4(a: usize, b: usize, c: usize, d: usize) -> u64 {
        HEARD.lock().unwrap().push(format!("original {a:x} {b:x} {c:x} {d:x}"));
        (a + b + c + d) as u64
    }

    extern "system" fn original5(a: usize, b: usize, c: usize, d: usize, e: usize) -> u64 {
        HEARD.lock().unwrap().push(format!("original {a:x} {b:x} {c:x} {d:x} {e:x}"));
        (a + b + c + d + e) as u64
    }

    /// With the heap not fed, a detour only counts and runs its function as it was, every argument passed on.
    #[test]
    fn a_call_is_heard_then_runs_as_it_was_with_every_argument() {
        set_sinks(Sinks {
            heard: |h| HEARD.lock().unwrap().push(format!("heard {}", HOOK_NAMES[h])),
            hooked: || {},
            feeding: || false,
            written: |_, _, _| panic!("nothing is fed"),
            cards_own: |_| {},
            flipped: |_, _| {},
        });
        AS_WAS[Hook::Kick as usize].store(original4 as *const () as usize, Ordering::Release);
        AS_WAS[Hook::DrawpacketBuild as usize].store(original5 as *const () as usize, Ordering::Release);
        HEARD.lock().unwrap().clear();
        assert_eq!(kick(1, 2, 3, 4), 10);
        assert_eq!(drawpacket_build(1, 2, 3, 4, 0x50), 0x5a);
        assert_eq!(
            *HEARD.lock().unwrap(),
            ["heard gctx_kick_q", "original 1 2 3 4", "original 1 2 3 4 50", "heard drawpacket_build"]
        );
    }
}
