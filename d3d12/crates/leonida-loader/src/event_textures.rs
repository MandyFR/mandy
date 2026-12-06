//! The texture block's three replacements of the title's own code, placed together or not at all
//! (`LEONIDA_EVENT_MEMORY`): the pieces' front end (the functions that give a buffer its GPU address or read one), the
//! streaming pager (`crate::event_pager`) and the mips' front end (the functions that name the memory of streamed
//! textures), in this order. The pager alone crashes the title at start, the pieces without it have no arena to take
//! their buffers from, and the mips without it have no handles to give out for the arena's memory.
//!
//! The front ends are in the application (they call the GPU layer, which this crate does not know): it gives them with
//! [`set_front`] before the image is loaded. All the entries of the two front ends and of the pager are compared with
//! the title's bytes before the first is written; when any differs, or a front end is missing, nothing of the three is
//! placed and a line at the info level says why. `LEONIDA_EVENT_PAGER=0` places none of the three (a diagnostic).
//!
//! The pieces' front end replaces the title's creation and lock of buffers whole, and tells the buffer objects of
//! `crate::wcheap_events` what its detours would have told (the creation's and the lock's); those two detours are not
//! placed then ([`placed`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// What the application does for the two front ends.
#[derive(Clone, Copy)]
pub struct Front {
    /// Whether every entry of the two front ends is the title's code as the build's tables name it (nothing is
    /// written); else why not.
    pub check: unsafe fn(base: usize, hash: &blake3::Hash) -> Result<(), String>,
    /// Places the pieces' replacements (after [`Front::check`] answered).
    pub place_pieces: unsafe fn(base: usize),
    /// Places the mips' replacements (after [`Front::check`] answered).
    pub place_mips: unsafe fn(base: usize),
}

static FRONT: OnceLock<Front> = OnceLock::new();
static PLACED: AtomicBool = AtomicBool::new(false);

/// Sets the front ends (once; a later call is ignored). Before the image is loaded.
pub fn set_front(front: Front) {
    let _ = FRONT.set(front);
}

/// Whether the three were placed: the title's creation and lock of buffers are the pieces' replacements then.
pub fn placed() -> bool {
    PLACED.load(Ordering::Acquire)
}

/// Places the pieces' front end, the pager and the mips' front end of the image mapped at `base`, in this order, all or
/// none. Returns whether they are placed. Nothing without `LEONIDA_EVENT_MEMORY`.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !crate::heap_events::asked() {
        return false;
    }
    if !crate::event_pager::pager_wanted() {
        tracing::info!(
            "event memory: the streaming pager, the pieces and the mips are not placed ({}=0): the title's own stay",
            crate::event_pager::EVENT_PAGER_ENV
        );
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("event memory: not the 1.0.2.1 executable; the streaming pager, the pieces and the mips are the title's");
        return false;
    }
    let Some(front) = FRONT.get() else {
        tracing::info!("event memory: the pieces and the mips have no front end here; none of the three replacements is placed");
        return false;
    };
    // SAFETY: the mapped image, its bytes read.
    if let Err(why) = unsafe { (front.check)(base, hash) } {
        tracing::info!("event memory: the pieces or the mips cannot be placed ({why}); the streaming pager, the pieces and the mips stay the title's");
        return false;
    }
    // SAFETY: as above.
    if !unsafe { crate::event_pager::postable(base, hash) } {
        tracing::info!("event memory: the streaming pager cannot be placed; the pieces and the mips stay the title's too");
        return false;
    }
    // SAFETY: the entries compared above; no title code runs yet.
    unsafe {
        (front.place_pieces)(base);
        crate::event_pager::place(base);
        (front.place_mips)(base);
    }
    PLACED.store(true, Ordering::Release);
    tracing::info!("event memory: the pieces, the streaming pager and the mips are placed together (LEONIDA_EVENT_MEMORY)");
    true
}
