//! Reflections traced for every pixel at every quality of the light, as the engine does at its finest alone (`full_reflections`).
//!
//! The engine's table of qualities says for each of its three kinds of reflecting surface whether half the pixels are enough. They are at each quality
//! but the finest. The option takes that one choice of the finest for those below it, and none of its other costs. The engine reads the table at each
//! of its resets, so that is where a change goes in ([`resetting`]), and one is asked for ([`waits`], [`crate::render::upscaler`]). From every pixel
//! back to half of them the two lists of tiles have to be two again: `reflection_tiles.rs` sees to that.
//!
//! What the table is like is the usual engine's knowledge (`leonida_game::hooks::GiLevels`).
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*};

use leonida_game::hooks::GiLevels;

static WANTED: AtomicBool = AtomicBool::new(false);
/// What the table says now, and where it is (nought: it is not to be changed).
static WRITTEN: AtomicBool = AtomicBool::new(false);
static TABLE: AtomicUsize = AtomicUsize::new(0);

/// The player wants it so or not.
pub fn set(on: bool) {
    WANTED.store(on, Relaxed);
}

/// The player changed it, and the engine has not made its reflections anew since.
pub(crate) fn waits() -> bool {
    WANTED.load(Relaxed) != WRITTEN.load(Relaxed) && TABLE.load(Relaxed) != 0
}

/// Where the switches of the qualities below the finest are in the table.
fn switches(below: std::ops::Range<usize>) -> impl Iterator<Item = usize> {
    below.flat_map(|row| (0..3).map(move |kind| row * GiLevels::ROW + GiLevels::HALF_GRID + 4 * kind))
}

/// # Safety
/// `table` has `GiLevels::SIZE` bytes that may be read and written, in fours.
unsafe fn at<'a>(table: usize, place: usize) -> &'a AtomicU32 {
    // SAFETY: by contract.
    unsafe { AtomicU32::from_ptr((table + place) as *mut u32) }
}

/// The engine's reset begins, before it makes anything anew; nothing is drawn meanwhile.
pub(crate) fn resetting() {
    let (table, on) = (TABLE.load(Relaxed), WANTED.load(Relaxed));
    if table == 0 || WRITTEN.swap(on, Relaxed) == on {
        return;
    }
    // SAFETY: the table `install` looked at.
    switches(0..GiLevels::ULTRA).for_each(|place| unsafe { at(table, place) }.store(u32::from(!on), Relaxed));
    tracing::info!("the engine: reflections are traced for {} from now on", if on { "every pixel" } else { "half the pixels, as each quality has it" });
}

/// Whether the table is as it came: half of them below the finest, and all there.
///
/// # Safety
/// As [`at`].
unsafe fn as_it_came(table: usize) -> bool {
    let all = |rows, says: u32| {
        // SAFETY: by contract.
        switches(rows).all(|place| unsafe { at(table, place) }.load(Relaxed) == says)
    };
    all(0..GiLevels::ULTRA, 1) && all(GiLevels::ULTRA..GiLevels::ULTRA + 1, 0)
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) {
    let levels = leonida_game::hooks::hooks(crate::title::BUILD).and_then(|hooks| hooks.gi_levels);
    let Some(table) = levels.map(|levels| base + levels.table) else {
        return tracing::warn!("the engine: no table of the light's qualities for this build: full_reflections does nothing");
    };
    // SAFETY: the engine's own table, which nobody reads yet.
    if !unsafe { as_it_came(table) } {
        return tracing::warn!("the engine: the table of the light's qualities is another: full_reflections does nothing");
    }
    TABLE.store(table, Relaxed);
    // (Before the engine makes them for the first time.)
    resetting();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_the_pixels_or_all_below_the_finest_quality() {
        let mut table = vec![7u32; GiLevels::SIZE / 4];
        for row in 0..=GiLevels::ULTRA {
            switches(row..row + 1).for_each(|place| table[place / 4] = u32::from(row != GiLevels::ULTRA));
        }
        let came = table.clone();
        let place = table.as_mut_ptr() as usize;
        // SAFETY: this test's own.
        let is = || unsafe { std::slice::from_raw_parts(place as *const u32, GiLevels::SIZE / 4) }.to_vec();
        // SAFETY: as above.
        assert!(unsafe { as_it_came(place) } && !waits());
        TABLE.store(place, Relaxed);
        set(true);
        assert!(waits());
        resetting();
        assert!(!waits());
        let changed: Vec<_> = (0..table.len()).filter(|&i| is()[i] != came[i]).map(|i| 4 * i).collect();
        assert_eq!(changed, [0x20, 0x24, 0x28, 0x120, 0x124, 0x128, 0x220, 0x224, 0x228]);
        // SAFETY: as above.
        assert!(switches(0..4).all(|at| is()[at / 4] == 0) && !unsafe { as_it_came(place) });
        set(false);
        resetting();
        assert_eq!(is(), came);
        TABLE.store(0, Relaxed);
        set(true);
        assert!(!waits(), "without the table there is nothing to change");
        set(false);
    }
}
