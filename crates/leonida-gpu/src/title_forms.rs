/// Switches of our own in the sources of some replacements (`#ifndef <switch>`, defined 1 there): on, the program does
/// something the title's does not; with 0 it is what it was before. The build compiles such a source a second time with
/// the switch 0, into the folder named here, and the loader takes that one with the variable of the switch's name at `0`:
/// the form to compare with is the replacement's own, not the translation's. No source has two of them. Shared by the
/// loader (`shader_replace`) and `apps/leonida/build.rs`.
const TITLE_FORMS: &[(&str, &str)] = &[
    // The resolves of the indirect light over time: a pixel's neighbours where its history is short.
    ("LEONIDA_STEADY_AMBIENT", "title-ambient"),
    // The atomics of the title's typed buffers as raw ones, which an Intel card loses: its build has typed ones
    // (`heap_atomics.hlsli`). The card says which is taken, with `LEONIDA_TABLE_ATOMICS`, not a variable of this name.
    (RAW_ATOMICS, "typed-atomics"),
];

/// The switch of [`TITLE_FORMS`] an Intel card turns off.
const RAW_ATOMICS: &str = "LEONIDA_RAW_ATOMICS";

/// As [`TITLE_FORMS`], but the build with the switch 0 is what an option of the player's needs, asked for at the start
/// and by no variable: it is no part of what names the first start's list, which nobody goes over again for it. A
/// source may have one of these and [`RAW_ATOMICS`]: the option is for NVIDIA's cards, the other build for Intel's.
const ASKED_FORMS: &[(&str, &str)] = &[
    // The reflections' rays: the place of a pixel's words counted in whole numbers, for a grid of every pixel
    // (`leonida_shader::emit::raw_reflections`, `count_places_whole`).
    ("LEONIDA_COUNT_IN_FLOATS", "whole-places"),
];

/// The folder of the builds a Radeon takes under Windows: the same sources compiled with dxc's `-Gis`, so without the
/// `fast` flag, which lets the card's compiler suppose that no number is ever infinite or not a number and take the
/// guards against them out ("0 times anything is 0", "is it finite"). AMD's does. In it, the folder's own replacements
/// and, in a folder of the same name, those of the switches of [`TITLE_FORMS`] that are not an Intel card's; for the view
/// heap every Radeon has alone (1,000,000 slots). Every other card, and Wine, keeps the builds beside it or in [`SOUND`].
const EXACT: &str = "exact";

/// The replacements no Radeon runs under Windows (`shader_replace::host_allows`), which have no build in [`EXACT`]: the
/// character rig's, the two for NVIDIA's cards alone, and the sun's shadows by tile (taken when they are asked for by
/// name, as they are for NVIDIA).
const NOT_ON_A_RADEON: [&str; 4] = [
    "0aa7934094794dbf.compute",
    "577248728544d74b.compute",
    "117143a278e9a631.compute",
    "191ecaed66eea3b1.compute",
];

/// The folder of the builds an Intel card takes under Windows, and a Radeon under Wine, of every replacement that traces: the
/// same sources behind `shaders/replace/sound_rays.hlsli`, so that a ray without a place, a way or sound ends meets nothing
/// and never reaches the card. In it the builds of the folder's own, with those for the large view heap beside them where an
/// Intel card takes them, and in a folder of the same name those with typed atomics ([`RAW_ATOMICS`]), an Intel card's.
/// (A Radeon under Windows has the like in [`EXACT`].) No other card takes one, or knows of them.
const SOUND: &str = "sound-rays";

/// The folder of the builds a card without ray queries takes (below DirectX ray tracing 1.1), of every replacement that
/// traces: the same sources with a `RayQuery` of ours in place of the card's, whose rays find nothing
/// (`shaders/replace/no_rays.hlsli`). Such a card's driver refuses the others. Without the `fast` flag, as [`EXACT`], for
/// the Radeons among them; its builds for the large view heap beside it. No card that traces takes one, or knows of them.
const NO_RAYS: &str = "no-rays";
