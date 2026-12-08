//! The title's root shader resource view setters, heard for the sizes of root views of the GPU layer
//! (`leonida_gpu` `event_rootsize`; `LEONIDA_EVENT_MEMORY`): a detour of each runs the title's function as it was and
//! then tells what it stored in its recording context, the view's address and its size.
//!
//! The setter `(context, address, size) -> size` stores the address and the size (a dword) in the context, and
//! marks the view dirty. The build's hash and each function's first bytes are compared before anything is written;
//! for any other build, or with the switch off, nothing is placed. The loader does not know the GPU layer: its
//! entries are given with [`set_sink`] by the crate that knows both.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::heap_layout::Function;

/// The GPU layer's entries.
#[derive(Clone, Copy)]
pub struct Sink {
    /// `learned(compute, address, size)`.
    pub learned: fn(bool, u64, u64),
    /// Both setters are detoured.
    pub hooked: fn(),
}

static SINK: OnceLock<Sink> = OnceLock::new();
/// Both detours are in.
static IN: AtomicBool = AtomicBool::new(false);

/// Sets the entries (once; a second call is ignored). The sink is given when the runtime's modules are made, after
/// the image is loaded: the layer is told the hooks are in when the second of the two is there.
pub fn set_sink(sink: Sink) {
    let _ = SINK.set(sink);
    told_hooked();
}

fn told_hooked() {
    static TOLD: AtomicBool = AtomicBool::new(false);
    if IN.load(Ordering::Acquire)
        && let Some(s) = SINK.get()
        && !TOLD.swap(true, Ordering::AcqRel)
    {
        (s.hooked)();
    }
}

/// Where each setter keeps what it stores in the recording context.
struct Setter {
    function: Function,
    address_at: usize,
    size_at: usize,
}

const GRAPHICS: Setter = Setter {
    function: Function { rva: 0x4F8_0240, entry: &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20], rip_relative: &[] },
    address_at: 0xDA40,
    size_at: 0xDA60,
};
// The load of a window's base, RIP-relative.
const COMPUTE: Setter = Setter {
    function: Function { rva: 0x248_FF90, entry: &[0x4C, 0x8B, 0x0D, 0x29, 0xDB, 0x98, 0x07], rip_relative: &[3] },
    address_at: 0xDAC0,
    size_at: 0xDAE0,
};

/// The setters as they were: graphics, compute.
static ORIGINALS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

fn setter(compute: bool, context: usize, address: u64, size: u64) -> u64 {
    let f: extern "system" fn(usize, u64, u64) -> u64 =
        // SAFETY: the function as it was, stored before its detour was written.
        unsafe { std::mem::transmute(ORIGINALS[usize::from(compute)].load(Ordering::Acquire)) };
    let result = f(context, address, size);
    if let Some(s) = SINK.get() {
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        let at = if compute { &COMPUTE } else { &GRAPHICS };
        // SAFETY: the title's recording context, alive for this call; what the setter just stored there.
        let (address, size) = unsafe {
            (((context + at.address_at) as *const u64).read_unaligned(), u64::from(((context + at.size_at) as *const u64).read_unaligned() as u32))
        };
        (s.learned)(compute, address, size);
    }
    result
}

extern "system" fn graphics(context: usize, address: u64, size: u64) -> u64 {
    setter(false, context, address, size)
}

extern "system" fn compute(context: usize, address: u64, size: u64) -> u64 {
    setter(true, context, address, size)
}

/// Detours the two setters in the image at `base`, when `LEONIDA_EVENT_MEMORY` asks and the build is 1.0.2.1.
/// Returns whether both are in (nothing is told otherwise: a size of one kind only would be taken for the other's).
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !crate::heap_events::asked() || !crate::hooks::is_build_1_0_2_1(hash) {
        return false;
    }
    // The pieces' front end replaces both setters whole (`crate::event_textures`) and tells the sizes itself.
    if crate::event_textures::placed() {
        tracing::debug!("hook: the root view setters are the pieces' replacements, which tell their sizes (root view sizes)");
        crate::event_hooks::record(crate::event_hooks::Group::RootSizes, 2, Vec::new());
        IN.store(true, Ordering::Release);
        told_hooked();
        return true;
    }
    for (placed, (name, s, hook, row)) in
        [("the graphics root view setter", &GRAPHICS, graphics as *const () as usize, 0), ("the compute root view setter", &COMPUTE, compute as *const () as usize, 1)]
    .into_iter()
    .enumerate()
    {
        let f = &s.function;
        // SAFETY: the table is for this exact image (its hash), mapped at `base`, and no title code runs yet.
        match unsafe { crate::detour::detour(base + f.rva, f.entry, f.rip_relative, hook, &ORIGINALS[row]) } {
            Ok(()) => tracing::debug!("hook: {name} at title+{:#x} (root view sizes)", f.rva),
            Err(e) => {
                tracing::warn!("hook {name} at title+{:#x} not placed: {e}; root views have no size (LEONIDA_EVENT_MEMORY)", f.rva);
                crate::event_hooks::record(crate::event_hooks::Group::RootSizes, placed, vec![name]);
                return false;
            }
        }
    }
    crate::event_hooks::record(crate::event_hooks::Group::RootSizes, 2, Vec::new());
    IN.store(true, Ordering::Release);
    told_hooked();
    true
}
