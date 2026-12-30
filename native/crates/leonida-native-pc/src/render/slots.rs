//! What is asked of a slot of our view heap for every view of every draw, all in one half of a line of the processor's cache.
//!
//! It lay in six lists before, one for each number. A draw of the game's names a dozen of some hundred thousand views, others than the draw before it, so
//! each number of each view was a line of its own to wait for, on a processor whose nearest caches hold none of them.
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64};

/// No stride a view has: nothing was written to the lists of shifts and strides for the slot so far.
pub(crate) const UNSAID: u32 = u32::MAX;

#[repr(C, align(32))]
pub(crate) struct Slot {
    /// The words tables have for the persistent place of this number, as they were written last: plain, and packed above (0: they never were).
    pub(super) told: AtomicU64,
    /// The card's address of the first byte of the slot's buffer view or constants (0: it shows none).
    pub(super) va: AtomicU64,
    /// Of a place that borrows a slot: its number and one (0: the place names its own). [`super::places::Places`] has it.
    pub(super) of: AtomicU32,
    /// The word that stands for the slot's constants by a short address (0: there is none).
    pub(super) short: AtomicU32,
    /// What the list of strides has for the slot, or [`UNSAID`].
    pub(super) stride: AtomicU32,
    /// The shift of its raw view in dwords, for the processor.
    pub(super) shift: AtomicU8,
    /// Whether it waits for a texture of the files (`COMING` and its like in `views.rs`). Whoever writes one has [`super::places::Places::making`] of the slot.
    pub(super) waits: AtomicU8,
    /// Whether the engine wrote the place of this number as an entry of a ready table: such a place may name another slot in the next moment.
    pub(super) ready: AtomicU8,
}

const _: () = assert!(size_of::<Slot>() == 32);

pub(crate) fn slots(count: u32) -> std::sync::Arc<[Slot]> {
    let slot = |_| Slot {
        told: AtomicU64::new(0),
        va: AtomicU64::new(0),
        of: AtomicU32::new(0),
        short: AtomicU32::new(0),
        stride: AtomicU32::new(UNSAID),
        shift: AtomicU8::new(0),
        waits: AtomicU8::new(0),
        ready: AtomicU8::new(0),
    };
    (0..count).map(slot).collect()
}

/// Has the processor fetch what lies at an address, if it can be read. (Nothing comes of it where it cannot.)
#[inline(always)]
pub(crate) fn soon(at: usize) {
    use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
    // SAFETY: a hint: it reads nothing and never faults.
    unsafe { _mm_prefetch::<_MM_HINT_T0>(at as *const i8) };
}
