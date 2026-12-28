//! A limit a program keeps by one compare, and what is over it left out: the compare is taken as true and those behind it
//! have fixed results for what it was false for (`LEONIDA_ALL_TILE_LIGHTS`, on unless `0`).
//!
//! What calls this file is left out of the key's sources (`option-only`, `super::amd::key_sources`): the programs of
//! [`LIMITS`] have a key of their own ([`keyed`]) and are translated again, no other is.
// Adapted from a GPL-3.0-or-later port (docs/credits.md).

use crate::ir::Program;

/// Each by the byte offset of its vector compare in the program's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lifted {
    pub limit: usize,
    /// The compares behind it, in the order of the code, and what each is for what is over the limit.
    pub over: &'static [(usize, bool)],
}

/// The programs, by their hash.
const LIMITS: &[(u64, Lifted)] = &[
    // CS_RTConstantCostShadowsTileClassificationNormalCones: which lights with a shadow are traced in a tile of 16 x 16
    // pixels, and with how many rays. It has room for the weights of 16 lights and leaves out every further one at 0x255c.
    // Nothing writes those lights' entries of the shadow mask's table then: they keep the clear value, which the lighting
    // takes for a block of the mask far outside its texture, and reads 0 there, all in shadow. On a night road with many
    // headlights that is a dark box of 16 pixels wherever a tile has more than 16.
    //
    // A light past the sixteenth is traced as the dimmest ones are, one ray in eight pixels: it is under 0.75 (0x2714),
    // 0.25 (0x2720) and 0.5 (0x2734) of the tile's light, over the two bounds for no ray (0x2754, 0x275c), and not one that
    // matters by itself (0x2764).
    (
        0x2620_6188_6907_2a85,
        Lifted {
            limit: 0x255c,
            over: &[(0x2714, true), (0x2720, true), (0x2734, true), (0x2754, false), (0x275c, false), (0x2764, false)],
        },
    ),
];

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_ALL_TILE_LIGHTS").ok().as_deref().map(str::trim) != Some("0"))
}

fn listed(hash: u64, on: bool) -> Option<Lifted> {
    LIMITS.iter().find(|e| on && e.0 == hash).map(|e| e.1)
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: the limit of every program.
    pub(super) static TEST: std::cell::Cell<Option<Lifted>> = const { std::cell::Cell::new(None) };
}

/// The limit lifted in `p`, the program emitted now, if its compares are where the entry has them: the limit's once, and
/// each other only behind it, on every path, so that what the limit's found is a value there. Otherwise none is lifted and
/// the program is as the title has it.
pub(super) fn of_this_program(p: &Program) -> Option<Lifted> {
    let lifted = listed(super::by_hash::current_hash(), on());
    #[cfg(test)]
    let lifted = lifted.or(TEST.get());
    lifted.filter(|&lifted| all_behind(p, lifted))
}

fn all_behind(p: &Program, lifted: Lifted) -> bool {
    let compares = |offset: usize| -> Vec<(usize, usize)> {
        (0..p.blocks.len())
            .flat_map(|b| (0..p.blocks[b].insts.len()).map(move |i| (b, i)))
            .filter(|&(b, i)| {
                let inst = &p.blocks[b].insts[i];
                inst.machine.offset == offset && inst.name().starts_with("v_cmp")
            })
            .collect()
    };
    let [(home, first)] = compares(lifted.limit)[..] else { return false };
    // The blocks a path from the entry reaches without the limit's compare.
    let mut around = vec![false; p.blocks.len()];
    let mut next = vec![0];
    while let Some(b) = next.pop() {
        if b != home && !std::mem::replace(&mut around[b], true) {
            next.extend(p.blocks[b].exit.successors());
        }
    }
    let behind = |(b, i): (usize, usize)| if b == home { i > first } else { !around[b] };
    lifted.over.iter().all(|&(offset, _)| {
        let sites = compares(offset);
        !sites.is_empty() && sites.into_iter().all(behind)
    })
}

/// `digest` (`super::by_hash::rules_for`) of the program `hash`, made another where a limit of its is lifted: every other
/// key stays as it was.
pub(super) fn keyed(digest: [u8; 32], hash: u64) -> [u8; 32] {
    keyed_as(digest, listed(hash, on()).is_some())
}

fn keyed_as(digest: [u8; 32], lifted: bool) -> [u8; 32] {
    if !lifted {
        return digest;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"LEONIDA_ALL_TILE_LIGHTS=1");
    h.update(include_str!("lifted_limits.rs").as_bytes());
    h.update(&digest);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_program_has_its_limit_lifted_and_a_key_that_says_so() {
        assert_eq!(LIMITS.iter().map(|e| e.0).collect::<Vec<_>>(), [0x2620_6188_6907_2a85]);
        for &(hash, lifted) in LIMITS {
            assert_eq!((listed(hash, true), listed(hash, false)), (Some(lifted), None));
            assert_eq!(listed(hash ^ 1, true), None);
            assert!(lifted.over[0].0 > lifted.limit && lifted.over.is_sorted_by(|a, b| a.0 < b.0));
        }
        assert_eq!(keyed_as([7; 32], false), [7; 32]);
        assert_ne!(keyed_as([7; 32], true), [7; 32]);
    }
}
