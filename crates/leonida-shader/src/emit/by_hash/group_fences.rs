// The entries of `by_hash::GROUP_FENCES`: data only, read by the code there (which says what an
// entry means); not part of the translator's identity (`crate::sources`): each program's cache
// key takes what applies to it (`crate::emit::rules_for`).
//
// The shadow masks of the lamps on every other pixel, in tiles of 8 x 8 whose 32 pixels are one
// wave. The tile's first lane alone finds whether one shade does for all of them, or where their own
// go, and writes that to group memory under a branch (`ds_write_b32`); every lane reads it where the
// branch has joined (`ds_read_b32`), to write its pixel or not. Read ahead of the write it is what
// the memory held before: a tile of 8 x 8 pixels in another's shade.
&[
    0x208e_39fa_fbdf_639d, // CS_GenerateShadowMasks_Checkerboard
    0x4760_8b6c_1315_2cd1, // CS_GenerateShadowMasksCheckerboard_SampleHairScreenSpace
    0x5cf0_0dc3_9042_edaf, // CS_GenerateShadowMasks_Checkerboard_NoHair
]
