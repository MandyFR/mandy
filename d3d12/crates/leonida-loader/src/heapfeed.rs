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

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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
        f(Hook::Flip, 0x267_84B0, entry(7, FLIP), &[3], args0 as *const () as usize),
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

/// The layer's entry told each call (`fn(hook number)`), 0 until [`set_sink`].
static SINK: AtomicUsize = AtomicUsize::new(0);
/// The layer's "every detour is in" entry (`fn()`), 0 until [`set_sink`].
static HOOKED: AtomicUsize = AtomicUsize::new(0);
/// Every detour is placed (the write-back's included).
static PLACED: AtomicBool = AtomicBool::new(false);
/// The functions as they were, by [`Hook`] number (the write-back's slot unused: `crate::heapevents` holds it).
static AS_WAS: [AtomicUsize; HOOKS_HEARD] = [const { AtomicUsize::new(0) }; HOOKS_HEARD];

/// Gives the entry each call is told to, and the one told once every detour is placed (at once if they are).
pub fn set_sink(sink: fn(usize), hooked: fn()) {
    SINK.store(sink as usize, Ordering::Release);
    HOOKED.store(hooked as usize, Ordering::Release);
    if PLACED.load(Ordering::Acquire) {
        hooked();
    }
}

/// Whether every detour is placed.
pub fn placed() -> bool {
    PLACED.load(Ordering::Acquire)
}

fn now_placed() {
    PLACED.store(true, Ordering::Release);
    let hooked = HOOKED.load(Ordering::Acquire);
    if hooked != 0 {
        // SAFETY: stored by `set_sink` from a `fn()`.
        let hooked: fn() = unsafe { std::mem::transmute(hooked) };
        hooked();
    }
}

/// Tells the layer a call of `hook` (title threads: the sink counts with atomics).
pub(crate) fn heard(hook: Hook) {
    let sink = SINK.load(Ordering::Acquire);
    if sink != 0 {
        // SAFETY: stored by `set_sink` from a `fn(usize)`.
        let sink: fn(usize) = unsafe { std::mem::transmute(sink) };
        sink(hook as usize);
    }
}

/// The function as it was for `hook`, with four register arguments (every function here takes four or fewer but
/// `drawpacket_build`; the ones it does not take are passed as they came, unread).
///
/// # Safety
/// The detour of `hook` is placed (its slot holds the function as it was).
unsafe fn as_was4(hook: Hook) -> extern "system" fn(usize, usize, usize, usize) -> u64 {
    // SAFETY: by the contract, stored before the detour was written.
    unsafe { std::mem::transmute(AS_WAS[hook as usize].load(Ordering::Acquire)) }
}

/// One detour of four register arguments or fewer: heard, then the function as it was.
macro_rules! detour4 {
    ($name:ident, $hook:expr) => {
        extern "system" fn $name(a: usize, b: usize, c: usize, d: usize) -> u64 {
            heard($hook);
            // SAFETY: this detour is placed only with its slot filled.
            let original = unsafe { as_was4($hook) };
            original(a, b, c, d)
        }
    };
}

detour4!(args0, Hook::Flip);
detour4!(enqueue_lists, Hook::EnqueueLists);
detour4!(enqueue_batch, Hook::EnqueueBatch);
detour4!(discard_batch, Hook::DiscardBatch);
detour4!(kick, Hook::Kick);
detour4!(kick_async, Hook::KickAsync);
detour4!(end_phase_submit, Hook::EndPhaseSubmit);
detour4!(material_create, Hook::MaterialCreate);
detour4!(material_set_param, Hook::MaterialSetParam);
detour4!(material_copy_param, Hook::MaterialCopyParam);
detour4!(material_set_texture, Hook::MaterialSetTexture);
detour4!(material_rebuild, Hook::MaterialRebuildTextures);
detour4!(material_bind, Hook::MaterialBind);
detour4!(record_rebuild, Hook::RecordRebuild);
detour4!(view_finish, Hook::ViewFinish);

/// `drawpacket_build(item, model, u8, u32, u8)`: its fifth argument is on the stack, passed on whole.
extern "system" fn drawpacket_build(item: usize, model: usize, a: usize, b: usize, e: usize) -> u64 {
    heard(Hook::DrawpacketBuild);
    // SAFETY: this detour is placed only with its slot filled; five arguments.
    let original: extern "system" fn(usize, usize, usize, usize, usize) -> u64 =
        unsafe { std::mem::transmute(AS_WAS[Hook::DrawpacketBuild as usize].load(Ordering::Acquire)) };
    original(item, model, a, b, e)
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

    #[test]
    fn a_call_is_heard_then_runs_as_it_was_with_every_argument() {
        set_sink(|h| HEARD.lock().unwrap().push(format!("heard {}", HOOK_NAMES[h])), || {});
        AS_WAS[Hook::Kick as usize].store(original4 as *const () as usize, Ordering::Release);
        AS_WAS[Hook::DrawpacketBuild as usize].store(original5 as *const () as usize, Ordering::Release);
        HEARD.lock().unwrap().clear();
        assert_eq!(kick(1, 2, 3, 4), 10);
        assert_eq!(drawpacket_build(1, 2, 3, 4, 0x50), 0x5a);
        assert_eq!(
            *HEARD.lock().unwrap(),
            ["heard gctx_kick_q", "original 1 2 3 4", "heard drawpacket_build", "original 1 2 3 4 50"]
        );
    }
}
