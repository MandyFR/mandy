//! Entries of `by_hash::IDLE_LDS_READS` that were added for captured LDS faults. The list file
//! is data only (not part of the translator's identity), so checking it here keeps the cache
//! entries of every other program as they are.

const IDLE_LDS_READS: &[u64] = include!("../src/emit/by_hash/idle_lds_reads.rs");

#[test]
fn plane_shot_uses_idle_lds_guard() {
    assert!(IDLE_LDS_READS.contains(&0xbad01f53f53248e5));
}

/// Each program once, and one of every kind of read its comments tell of; not the five whose
/// reads were found to stay inside the memory by themselves.
#[test]
fn the_reads_found_by_going_over_every_program_are_named_once() {
    let mut once = IDLE_LDS_READS.to_vec();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), IDLE_LDS_READS.len(), "a program named twice");
    for h in [
        0x24a83bd1f400880f, // a sum over the group
        0x407d9e8a4dae72e5, // a sky's light
        0x1e39de85388c6540, // a picture's blocks
        0x888af37a584acf98, // shadows with the hair looked up in the picture
        0x4031c6c05fa7ec48, // a resolve of the reflections
        0x11276d0c8bbe180a, // a prepass of the rays
        0x3b4f6eb5edb79848, // the screen probes
        0x04e36794ef6fdf63, // the shadow masks' smoothing
        0x369cbe906ea72764, // a list shared among the lanes
        0x9fe711566bec0d0a, // the particles' makers
        0x98fef92f7a6d825e, // a trail of decals
        0x4e9b58cc637d9272, // the sun shadow's tiles
    ] {
        assert!(IDLE_LDS_READS.contains(&h), "{h:#018x}");
    }
    for h in [0x105a79dad3c5dfbf, 0x2da4beb386509b77, 0x38a65783327c30b6, 0x3eed5349508763fb, 0x5c6224a6bc3a4066] {
        assert!(!IDLE_LDS_READS.contains(&h), "{h:#018x}");
    }
}

/// The program that takes a register of a row by each lane's own number runs with two console lanes to a
/// thread: as two host waves that exchange, a wait of the whole group stood in a loop the lanes leave one
/// by one.
#[test]
fn no_wait_of_the_group_stands_in_the_shadow_cones_loop() {
    let rules = include_str!("../src/emit/by_hash/whole.rs");
    let of = |rule: &str| rules.matches(&format!("(0x2620_6188_6907_2a85, Rule::{rule}),")).count();
    assert_eq!((of("LanePairs"), rules.matches("0x2620_6188_6907_2a85").count()), (1, 1));
}
