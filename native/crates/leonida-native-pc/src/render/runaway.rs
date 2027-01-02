//! The screen's particles ask for no more groups than a card may be given.
//!
//! Direct3D promises 65,535 groups along each axis. The engine takes the count of one program, `ptfx_CS_PreRenderViewportSprite`, from what is on
//! the screen, and in an explosion it can be any number: cards were lost in it. The usual engine holds the program to the same limits (`indirect.rs`
//! of `leonida-gpu`). (Origin: NOTICE.md.)
//!
//! This is for a dispatch whose numbers the processor has. One whose numbers the card reads runs as the engine made it: they would have to be read
//! and written by a program of ours first, in front of everything the dispatch binds.
//!
//! `LEONIDA_NATIVE_PARTICLES_BOUND=0`: the numbers go to the card as they are.
use std::sync::OnceLock;

const PARTICLES: u64 = 0x186d_e577_8eb5_55c8;
/// The most groups along an axis, and of one dispatch: one of more than that is no count of anything.
pub(super) const AXIS: u32 = 65_535;
const MOST: u64 = 1 << 20;

/// Whether the dispatches of a compute program are held to it.
pub(super) fn bounds(compute: Option<u64>) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    compute == Some(PARTICLES) && *ON.get_or_init(|| std::env::var("LEONIDA_NATIVE_PARTICLES_BOUND").map_or(true, |v| v.trim() != "0"))
}

/// What is dispatched for so many: at most [`AXIS`] along each axis, and nothing past [`MOST`] in all.
pub(super) fn bounded(groups: [u32; 3]) -> [u32; 3] {
    let groups = groups.map(|n| n.min(AXIS));
    // (Three numbers of 16 bits: the product fits.)
    if groups.iter().map(|&n| u64::from(n)).product::<u64>() > MOST { [0; 3] } else { groups }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_count_a_card_may_be_given_stays_and_no_other() {
        for kept in [[0, 1, 1], [1, 1, 1], [240, 135, 1], [AXIS, 16, 1], [1, AXIS, 1], [1024, 1024, 1]] {
            assert_eq!(bounded(kept), kept);
        }
        assert_eq!(bounded([AXIS + 1, 1, 1]), [AXIS, 1, 1]);
        assert_eq!(bounded([u32::MAX, 0, 1]), [AXIS, 0, 1]);
        for runaway in [[1024, 1024, 2], [AXIS, 17, 1], [u32::MAX, u32::MAX, 1], [u32::MAX; 3]] {
            assert_eq!(bounded(runaway), [0; 3], "{runaway:?}");
        }
        assert!(bounds(Some(PARTICLES)) && !bounds(Some(PARTICLES + 1)) && !bounds(None));
    }
}
