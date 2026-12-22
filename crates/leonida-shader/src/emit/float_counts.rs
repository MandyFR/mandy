//! What the float modes ([`super::passes::FastMath`]) make of a program, counted where a tool
//! asks ([`with`]) and nowhere else: the translations are the same either way.

use std::cell::Cell;

/// The counts of a program's translation, the last of the forms tried.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FloatCounts {
    /// The legacy products of two factors (not a value by itself) the program asks.
    pub legacy_products: u32,
    /// The zero tests of legacy products left in the code.
    pub zero_tests: u32,
    /// The f32 sums, differences and products in the code.
    pub sums_and_products: u32,
    /// Those the host's compiler may reorder and fuse.
    pub fast: u32,
    /// The f32 multiply-adds in the code.
    pub multiply_adds: u32,
    /// Whether the program traces rays through the host's ray queries.
    pub ray_queries: bool,
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    /// The legacy products lowered since the last [`begin`].
    static LEGACY: Cell<u32> = const { Cell::new(0) };
    static LAST: Cell<FloatCounts> = const {
        Cell::new(FloatCounts { legacy_products: 0, zero_tests: 0, sums_and_products: 0, fast: 0, multiply_adds: 0, ray_queries: false })
    };
}

/// Runs `f`, one translation, and gives its counts too.
pub fn with<R>(f: impl FnOnce() -> R) -> (R, FloatCounts) {
    LEGACY.set(0);
    LAST.set(FloatCounts::default());
    let r = crate::ir::scoped(&ON, true, f);
    (r, LAST.get())
}

/// A form of the program is about to be lowered.
pub(super) fn begin() {
    if ON.get() {
        LEGACY.set(0);
    }
}

/// A legacy product of two factors is being lowered.
pub(super) fn legacy_product() {
    if ON.get() {
        LEGACY.set(LEGACY.get() + 1);
    }
}

/// The code of a form of the program is finished: its counts, and whether it has ray queries.
pub(super) fn note(counts: impl FnOnce() -> (FloatCounts, bool)) {
    if ON.get() {
        let (counts, ray_queries) = counts();
        LAST.set(FloatCounts { legacy_products: LEGACY.get(), ray_queries, ..counts });
    }
}
