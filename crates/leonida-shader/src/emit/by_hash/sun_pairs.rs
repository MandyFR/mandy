// The entries of `by_hash::SUN_PAIRS`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // The sun's two tiled cascade shadow programs without the PPPC paths: 8 x 16 threads, two
    // console waves to a group, one 16 x 16-pixel tile each, no LDS, no `s_barrier`. Their
    // wave-wide values (the "every lane's weights are 1.0" and "every lane holds the first
    // lane's value" tests, the wave's least and greatest depth ratio from `v_min_f32` /
    // `v_max_f32` rows, `v_permlanex16_b32` and `v_readlane_b32` of lanes 32 and 0) are the
    // 64-lane wave's in lane pairs, where a host thread holds console lanes n and n + 32:
    // min, max, and, or and integer counts give the same bits in any order, and a lane read
    // picks its half. Without the entry they take the approximate local-waves form on a
    // 32-lane host, each half-wave deciding those values for itself. Lane pairs need no group
    // barrier: 64 host threads a group, a console wave to a host wave. Commit d01ef0eff took
    // them out of lane pairs after dark tile-sized blocks in sun shadows on foliage, fences and
    // clothes, the cause left open; so they take it only with `LEONIDA_SUN_SHADOW_PAIRS=1`,
    // for the A/B with captures.
    0x922e1d0ee1e19a85, // CS_ShadowRenderTiledCascadesAlphaCB
    0xbe6ce5d849d51127, // CS_ShadowRenderTiledCascadesCB
]
