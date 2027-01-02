//! A program whose dispatch the layer folds: what it asks in y comes in y and z, and is put together here again.
//!
//! Direct3D 12 promises 65,535 thread groups along each axis. The programs of [`PROGRAMS`] are dispatched with more in y,
//! and z is always 1. The layer gives such a dispatch as `(x, y / k, k)` (`leonida-gpu` `indirect::fold`), every side within
//! the promise, and the program reads the number of its group in y as `y | z << 16`. So each group has a number of its own,
//! as y is below 65,536. Where nothing is folded z is 0, and the program is what it was for every group.
//!
//! The numbers over 65,535 are others than the title's, and with a remainder a few are missing. That is right for a program
//! that takes the number as the seed of random numbers and for nothing else. No other may stand in [`PROGRAMS`].
//!
//! What calls this file is left out of the key's sources (`option-only`, `super::amd::key_sources`): the programs of
//! [`PROGRAMS`] have a key of their own ([`keyed`]) and are translated again, no other is.

use super::bitcode::{Bin, Module, V};

/// The programs, by their hash.
const PROGRAMS: &[u64] = &[
    // CSVegetationPtFxOBBGpuSpawn: leaves that come off plants where something goes through them. A group for each 64 plants
    // in x, and for each random point of a box in y: the box's volume times the effect's density, which nothing bounds. The
    // number in y stands in two places, both the seed of the point (0x74, its low 24 bits after an addition; 0x4b4, times a
    // constant).
    0xe75a_b410_050a_e3e0,
];

/// Whether the program `hash` puts the number of its group together from y and z, so that its dispatch may be folded.
pub fn folds_groups(hash: u64) -> bool {
    PROGRAMS.contains(&hash)
}

/// Whether the program emitted now does ([`folds_groups`]).
pub(super) fn of_this_program() -> bool {
    folds_groups(super::by_hash::current_hash())
}

/// The number of a group in y from its numbers in the dispatch.
pub(super) fn joined(m: &mut Module, block: usize, y: V, z: V) -> V {
    let by = m.i32(16);
    let high = m.bin(block, Bin::Shl, z, by);
    m.bin(block, Bin::Or, y, high)
}

/// `digest` (`super::by_hash::rules_for`) of the program `hash`, made another where its group's number is put together:
/// every other key stays as it was.
pub(super) fn keyed(digest: [u8; 32], hash: u64) -> [u8; 32] {
    if !folds_groups(hash) {
        return digest;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"folded groups");
    h.update(include_str!("folded_groups.rs").as_bytes());
    h.update(&digest);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_program_is_folded_and_has_a_key_that_says_so() {
        let leaves = 0xe75a_b410_050a_e3e0;
        assert_eq!(PROGRAMS, [leaves]);
        assert!(folds_groups(leaves) && !folds_groups(leaves ^ 1) && !folds_groups(0));
        assert_ne!(keyed([7; 32], leaves), [7; 32]);
        assert_eq!(keyed([7; 32], leaves ^ 1), [7; 32]);
    }
}
