// The entries of `by_hash::ROOT_LISTS`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
//
// The first thirteen from another port (docs/credits.md), which measured each of its list on an RTX 4060 in
// town, or driving for the two that weigh most there: at least 0.05 ms of the card a frame less for every one
// (2af1 1.38 -> 0.71 ms, 3b8e 1.81 -> 1.32, 4b3d 0.31 -> 0.20). Its compute programs need no entry here: all
// read their lists so. The pixel programs it lists that have a replacement in `shaders/replace` are not here:
// a replacement's program keeps the plain lists.
&[
    0x2af15279e972b948,
    0x4b3d2c8f7a15e7a1,
    0xd4f7cbbbf181e452,
    0x60aa3af524b8e3d4,
    0xa6e15c9b7799fbf5,
    0x19acd330dacc8f32,
    0x11f05e25425baf60,
    0x74d016634e50b80e,
    0xd42a2d8a9d2c954a,
    0x7bdefdfde461f6e3,
    0x3b8e20bfbc47af72,
    0x43e24028d4a1faef,
    0x43fc2af1f70920f1,
    // Full-screen passes, one draw a frame each (0.3 to 0.9 ms on an RTX 4070 Laptop at 1440p): the words are
    // read by every pixel and set once.
    0x48e74d16cbfa45e3,
    0x1cd9bc634417a981,
    0xa9a0b814cd938ec0,
]
