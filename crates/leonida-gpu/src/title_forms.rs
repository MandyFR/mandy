/// Switches of our own in the sources of some replacements (`#ifndef <switch>`, defined 1 there): on, the program does
/// something the title's does not; with 0 it is what it was before. The build compiles such a source a second time with
/// the switch 0, into the folder named here, and the loader takes that one with the variable of the switch's name at `0`:
/// the form to compare with is the replacement's own, not the translation's. No source has two of them. Shared by the
/// loader (`shader_replace`) and `apps/leonida/build.rs`.
const TITLE_FORMS: &[(&str, &str)] = &[
    // 34fb51b8a0312e82: the indirect light's neighbours where a pixel's history is short.
    ("LEONIDA_STEADY_AMBIENT", "title-ambient"),
];
