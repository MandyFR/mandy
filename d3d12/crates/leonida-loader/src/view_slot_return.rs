//! The title's `desc_view_pool_free` told to the GPU layer (`LEONIDA_VIEW_SLOT_RETURN=1`, off by default).
//!
//! A detour that tells the layer and then runs the title's function as it was, at once (the slot is not held
//! back from the pool).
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

/// Whether the title's free is held back from its pool until no list in flight can name the slot
/// (`LEONIDA_EVENT_MEMORY`, `leonida_gpu::slotfree`): the detour then does not run the title's function itself, the
/// layer runs it later, at [`original`]. With the switch off the title's function runs at once, as before.
pub fn held() -> bool {
    crate::heap_events::asked()
}

/// `desc_view_pool_free` as it was, as an address (0 until the detour is placed): what the layer calls when the slot goes
/// back to the pool ([`held`]).
pub fn original() -> usize {
    AS_WAS.load(Ordering::Acquire)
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
        let _ours = leonida_core::title_stats::enter(leonida_core::title_stats::Cat::Detour);
        // SAFETY: stored by `set_sink` from a `fn(u64)`.
        let sink: fn(u64) = unsafe { std::mem::transmute(sink) };
        sink(slot);
        if held() {
            // The layer pushes the slot onto the title's pool when it is time; nothing a caller reads is in `rax`.
            return 0;
        }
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
    // SAFETY: as ours.
    unsafe { place_if(asked(), base, hash) }
}

/// [`place`], with the switch's answer given.
///
/// # Safety
/// As [`place`].
unsafe fn place_if(asked: bool, base: usize, hash: &blake3::Hash) -> bool {
    if !asked && !held() {
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{VIEW_SLOT_RETURN_ENV}: not the 1.0.2.1 executable; the host keeps what freed view slots showed");
        return false;
    }
    // SAFETY: as ours.
    unsafe { place_at(base + RVA) }
}

/// The detour at `target`, whose first bytes must be [`ENTRY`] (compared before anything is written).
///
/// # Safety
/// As [`place`], for `target` in the mapped image.
unsafe fn place_at(target: usize) -> bool {
    // SAFETY: the entry's bytes are compared by `detour` before it writes; no title code runs yet.
    match unsafe { crate::detour::detour(target, &ENTRY, &RIP_RELATIVE, freed as *const () as usize, &AS_WAS) } {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("{VIEW_SLOT_RETURN_ENV}: desc_view_pool_free at {target:#x} not placed: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hash of the 1.0.2.1 build's prefix.
    fn build_hash() -> blake3::Hash {
        let hex = format!("b99f876b74d4a77f{}", "0".repeat(48));
        blake3::Hash::from_hex(hex).expect("64 hex digits")
    }

    #[test]
    fn the_entry_is_a_whole_displaced_prologue_with_its_displacement_inside() {
        assert!((5..=15).contains(&ENTRY.len()));
        assert!(RIP_RELATIVE.iter().all(|&at| at + 4 <= ENTRY.len()));
    }

    #[test]
    fn nothing_is_placed_while_off() {
        let image = [0u8; 64];
        // SAFETY: nothing is read or written: off returns first.
        assert!(!unsafe { place_if(false, image.as_ptr() as usize, &build_hash()) });
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        let image = [0u8; 64];
        let other = blake3::hash(b"another build");
        // SAFETY: nothing is read or written: the hash is refused first.
        assert!(!unsafe { place_if(true, image.as_ptr() as usize, &other) });
    }

    #[test]
    fn nothing_is_written_when_the_prologue_is_not_the_entry() {
        let mut code = vec![0x90u8; 64];
        code[..ENTRY.len() - 1].copy_from_slice(&ENTRY[..ENTRY.len() - 1]);
        code[ENTRY.len() - 1] ^= 0xFF; // the last byte differs
        let before = code.clone();
        // SAFETY: a buffer of ours; the bytes differ, so the detour refuses before it writes.
        assert!(!unsafe { place_at(code.as_ptr() as usize) });
        assert_eq!(code, before);
    }

    #[test]
    fn the_sink_is_given_before_the_detour_runs() {
        fn sink(_: u64) {}
        set_sink(sink);
        assert_ne!(SINK.load(Ordering::Acquire), 0);
    }
}
