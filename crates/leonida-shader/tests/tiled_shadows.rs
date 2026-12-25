//! The rules by hash of the tiled shadow programs, read from their data files as
//! `emit::by_hash` reads them (`include!`).
//!
//! Here, not in `src/emit/by_hash.rs`: that file is among the translator's sources
//! (`leonida_shader::sources`), and a test added to it would change the key of every kept
//! translation. The data files are not.

/// The names the entries of `WHOLE` give their rule by (`by_hash::Rule`, which is the
/// crate's own).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    WaveWide,
    LanePairs,
    LanePairsFirst,
    ConsoleBranches,
    WaveWideMade,
    LocalWaves,
}

const WHOLE: &[(u64, Rule)] = include!("../src/emit/by_hash/whole.rs");
const STRIPPED_GONE: &[u64] = include!("../src/emit/by_hash/stripped_gone.rs");

/// The tiled shadow variants, first the eleven with no code that moves values between lanes: on a host of
/// 32-lane waves, in lane pairs before any other form (`by_hash::rule_of` is `WHOLE`'s
/// first entry for the hash). Each also stays in `STRIPPED_GONE`: `emit_forms` goes on to
/// the stripped forms when lane pairs refuse a program, and those keep their marks only
/// for the programs that list names.
///
/// And the six of the sun's cascades that do move values between lanes: a half-wave deciding for itself picks another
/// filter than the other half where shadows lie over each other.
#[test]
fn tiled_shadows_are_lane_pairs() {
    let programs: [(u64, &str); 17] = [
        (0x804b342cb4b9d1e9, "CS_ShadowRenderTiledMiscCB"),
        (0x65de113e23fa4fdd, "CS_ShadowRenderTiledMisc"),
        (0x466ec41d3f9d24c0, "CS_ShadowRenderTiledMiscPPPC"),
        (0x56f3bf2d9388e5a7, "CS_ShadowRenderTiledMiscCBPPPC"),
        (0x31d703207b51549a, "CS_ShadowRenderTiledMiscAlpha"),
        (0x240cb516c1af0bc3, "CS_ShadowRenderTiledMiscHair"),
        (0x1d44a723bdebbf27, "CS_ShadowRenderTiledMiscHairAlpha"),
        (0xb4b0427232707598, "CS_ShadowRenderTiledMiscHairPPPC"),
        (0xabd7a22106898c66, "CS_ShadowRenderTiledMiscHairAlphaPPPC"),
        (0xab5455fc6abb804f, "CS_ShadowRenderTiledCascadesAlpha"),
        (0xd7db57731ada919b, "CS_ShadowRenderTiledCascadesAlphaPPPC"),
        (0xf133e35efed2a48a, "CS_ShadowRenderTiledCascadesAlphaCBPPPC"),
        (0x20b78ee12ecdb57d, "CS_ShadowRenderTiledCascadesCBPPPC"),
        (0xce79e9eba7ae0348, "CS_ShadowRenderTiledCascadesPPPC"),
        (0xfa0bd10a35bfef3c, "CS_ShadowRenderTiledMiscAlphaPPPC"),
        (0x922e1d0ee1e19a85, "CS_ShadowRenderTiledCascadesAlphaCB"),
        (0xbe6ce5d849d51127, "CS_ShadowRenderTiledCascadesCB"),
    ];
    for (hash, name) in programs {
        let rule = WHOLE.iter().find(|e| e.0 == hash).map(|e| e.1);
        assert_eq!(rule, Some(Rule::LanePairs), "{name} ({hash:016x})");
        assert!(
            STRIPPED_GONE.contains(&hash),
            "{name} ({hash:016x}): its stripped form would lose its marks"
        );
    }
}

/// The two tile classifiers that compare every pixel's record with the first marked lane's: in lane pairs, where the
/// first lane is the console wave's (`emit::buffer_tests` has a program of that shape run both ways).
#[test]
fn tiles_of_one_record_are_told_by_the_whole_wave() {
    for (hash, name) in [(0x0e90505eff274aa4u64, "CS_ProjDecalClassify"), (0x41aa4d3d51094531, "CS_EntityFireClassify")] {
        let rule = WHOLE.iter().find(|e| e.0 == hash).map(|e| e.1);
        assert_eq!(rule, Some(Rule::LanePairsFirst), "{name} ({hash:016x})");
    }
}
