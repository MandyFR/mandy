/// Switches of our own in the sources of some replacements (`#ifndef <switch>`, defined 1 there): on, the program does
/// something the title's does not; with 0 it is what it was before. The build compiles such a source a second time with
/// the switch 0, into the folder named here, and the loader takes that one with the variable of the switch's name at `0`:
/// the form to compare with is the replacement's own, not the translation's. No source has two of them. Shared by the
/// loader (`shader_replace`) and `apps/leonida/build.rs`.
const TITLE_FORMS: &[(&str, &str)] = &[
    // The resolves of the indirect light over time: a pixel's neighbours where its history is short.
    ("LEONIDA_STEADY_AMBIENT", "title-ambient"),
];

/// As [`TITLE_FORMS`], but the build with the switch 0 is what an option of the player's needs, asked for at the start
/// and by no variable: it is no part of what names the first start's list, which nobody goes over again for it. No
/// source has one of these and one of those.
const ASKED_FORMS: &[(&str, &str)] = &[
    // The reflections' rays: the place of a pixel's words counted in whole numbers, for a grid of every pixel
    // (`leonida_shader::emit::raw_reflections`, `count_places_whole`).
    ("LEONIDA_COUNT_IN_FLOATS", "whole-places"),
];
