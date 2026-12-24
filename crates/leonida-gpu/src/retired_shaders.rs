/// Replacements whose files are never used, from any folder: they were found
/// to break the picture (another port retired them; `docs/credits.md`). Their
/// sources stay in `shaders/replace`, the build does not compile them, and the
/// loader skips their files by name, so an older package's copy that an update
/// leaves in place is not taken either. Take a name out when a fixed
/// replacement comes back. Shared by the loader (`shader_replace`) and
/// `apps/leonida/build.rs`.
const RETIRED: &[&str] = &[
    // Vertex explosions on palms, plants and ground cover.
    "adc5c689b0552cc2.mesh",
    "89a622617919c92a.mesh",
    "a6a6702e5c2a8ba9.mesh",
    "b7a81f5b96f4ca93.mesh",
    // The foliage pixel programs paired with the mesh programs above, and graphics
    // replacements whose user-data rows miss the NVIDIA zero row (`USER_ZERO`):
    // black objects, red foliage flicker and trees swapping models on NVIDIA.
    "64ea0f3428db6a24.pixel",
    "6539386abadf88c7.pixel",
    "43e24028d4a1faef.pixel",
    "43fc2af1f70920f1.pixel",
    "456f02b52910aabc.pixel",
    "2d0cace65bc05bb2.pixel",
    "e732a8b4bea4c0dd.vertex",
    "1d7b30217b395cd8.vertex",
    "23f70fe3863757dc.vertex",
    "25ebc92075b62822.vertex",
    "72c739b61097456d.vertex",
    "f841ad74ec6e7367.mesh",
    "5bd95fdec765c0d6.mesh",
    // The local light march's bright blocks in a nightclub's fog.
    "6697dff15287e544.compute",
    // Breakable glass without cracks: blocks the quad mask variants and passes 64 root
    // dwords, so whole vehicle windows and tail lights go blank at some view angles.
    "5630e9f88a7bf24d.pixel",
];
