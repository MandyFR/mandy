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
