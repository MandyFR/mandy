//! The title's `desc_view_pool_free` told to the GPU layer (`LEONIDA_VIEW_SLOT_RETURN=1`, off by default).
//!
//! Ported from CNF-Larp (GPL-3.0-or-later) `apps/larp/src/hooks.rs` (`view_pool_free`, `view_pool_freed`) and
//! `crates/larp-game/src/hooks.rs` (the build's entry), with Moon's leave; reduced to a detour that tells the
//! layer and then runs the title's function as it was, at once (CNF's also holds the slot back from the pool).
//!
//! `desc_view_pool_free(slot)` gives a slot of the view heap's pool of single views back by storing the free
//! list's link into the first dword of the slot's 32-byte record; no device call. Its callers reach it through
//! a jump and a tail call, and the function returns nothing a caller reads. The loader does not know the GPU
//! layer (`leonida-gpu` is above it): the layer's entry is given with [`set_sink`], by the crate that knows both.
//!
//! The build's hash and the entry's bytes are compared before anything is written; for any other build, or with
//! the switch off, nothing is placed and the title's function is untouched.

use std::sync::atomic::{AtomicUsize, Ordering};

/// `LEONIDA_VIEW_SLOT_RETURN=1`: the freed slots are told to the layer (the layer's own switch is the same).
pub const VIEW_SLOT_RETURN_ENV: &str = "LEONIDA_VIEW_SLOT_RETURN";

/// `desc_view_pool_free` in the 1.0.2.1 image: `mov rax, rcx; sub rax, [rip + the pool's base]`. The
/// displacement at offset 6 is RIP-relative.
const RVA: usize = 0x4FB_0580;
const ENTRY: [u8; 10] = [0x48, 0x89, 0xC8, 0x48, 0x2B, 0x05, 0x5E, 0x6F, 0x63, 0x02];
const RIP_RELATIVE: [usize; 1] = [6];

/// The layer's entry (`fn(slot: u64)`), 0 until [`set_sink`].
static SINK: AtomicUsize = AtomicUsize::new(0);
/// `desc_view_pool_free` as it was.
static AS_WAS: AtomicUsize = AtomicUsize::new(0);

/// Whether the switch asks for the detour.
pub fn asked() -> bool {
    std::env::var_os(VIEW_SLOT_RETURN_ENV).is_some_and(|v| v != "0")
}

/// Gives the entry the detour tells a freed slot to: the address of the title's record, before the title's
/// function runs. Called on any thread of the title.
pub fn set_sink(sink: fn(u64)) {
    SINK.store(sink as usize, Ordering::Release);
}

/// In place of `desc_view_pool_free(slot)`: the layer is told, then the function as it was runs. Its `rax` was a
/// compare-and-exchange's leftover that no caller reads; it is passed on all the same.
extern "system" fn freed(slot: u64) -> u64 {
    let sink = SINK.load(Ordering::Acquire);
    if sink != 0 {
        // SAFETY: stored by `set_sink` from a `fn(u64)`.
        let sink: fn(u64) = unsafe { std::mem::transmute(sink) };
        sink(slot);
    }
    // SAFETY: the function as it was, stored before the detour was written.
    let original: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(AS_WAS.load(Ordering::Acquire)) };
    original(slot)
}

/// Places the detour for the image mapped at `base` whose original BLAKE3 is `hash`, when the switch asks and the
/// build is 1.0.2.1. Returns whether it was placed.
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{VIEW_SLOT_RETURN_ENV}: not the 1.0.2.1 executable; the host keeps what freed view slots showed");
        return false;
    }
    // SAFETY: the table is for this image (its hash), mapped at `base`; the entry's bytes are compared by `detour`
    // before it writes; no title code runs yet.
    match unsafe { crate::detour::detour(base + RVA, &ENTRY, &RIP_RELATIVE, freed as *const () as usize, &AS_WAS) } {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("{VIEW_SLOT_RETURN_ENV}: desc_view_pool_free at title+{RVA:#x} not placed: {e}");
            false
        }
    }
}
