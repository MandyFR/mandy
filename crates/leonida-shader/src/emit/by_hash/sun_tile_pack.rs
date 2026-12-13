// The entries of `by_hash::SUN_TILE_PACK`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // CS_DepthProcessingHBO (2f03a2df10503cef) writes one byte of flags per 16 x 16-pixel tile
    // of the sun's shadows: s46 = (s20 << 4) | s8 (0x1330 `s_lshl_b32 s9, s20, 4`, 0x1354
    // `s_or_b32 s46, s8, s9`), stored by `image_store` at 0x13e4 into an 8-bit unsigned view.
    // s8 is at most 15 (`s_and_b32 s12, s21, 15` or 2, at 0x1318-0x1328, then the first lane's,
    // 0x1348), but s20 is the OR over the whole wave of each lane's flag word (0x0ba4-0x0be8,
    // `v_or_b32` DPP rows, `v_permlanex16_b32`, `v_readlane_b32`), masked nowhere to four bits:
    // with a bit above the fourth set the value is past 255. The console's store keeps the low byte; a host's
    // conversion to an 8-bit unsigned format clamps it to 255, which sets bit 1 ("skip the
    // shadow classification") and leaves the tile black in the sun. The two words below make
    // the byte itself: s9 = s20 & 15, s46 = (s9 << 4) + s8. With s8 below 16 the add is the
    // or, so s46 is ((s20 << 4) | s8) & 255, the byte the console stores. SCC, which both
    // replaced instructions set, is written again by `s_lshl_b32` at 0x1390 before anything
    // reads it, and s9 by the load at 0x1358.
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1330,
        to: 0x1334,
        words: &[0x8709_8F14], // s_and_b32 s9, s20, 15
        every_host: true,
    },
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1354,
        to: 0x1358,
        words: &[0x98AE_0809], // s_lshl4_add_u32 s46, s9, s8
        every_host: true,
    },
]
