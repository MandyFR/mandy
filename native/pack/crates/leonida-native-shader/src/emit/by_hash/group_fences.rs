// The entries of `by_hash::GROUP_FENCES`: data only, read by the code there (which says what an
// entry means); each program's key takes what applies to it (`crate::emit::rules_for`).
//
// All in groups of one wave, some of whose lanes write to group memory under a branch what others
// need where the branch has joined. Each was read in the disassembly for the classic renderer, whose
// table this is; `tools/lane-order` lists them (`branch`). Two of its entries are not here: the
// second forms of the mask under water are written anew, without group memory
// (`pack/shaders/replace`).
&[
    // The shadow masks of the lamps on every other pixel, in tiles of 8 x 8 whose 32 pixels are one
    // wave. The tile's first lane alone finds whether one shade does for all of them, or where their
    // own go, and writes that (`ds_write_b32`); every lane reads it (`ds_read_b32`), to write its
    // pixel or not. Read ahead of the write it is what the memory held before: a tile of 8 x 8
    // pixels in another's shade.
    0x208e_39fa_fbdf_639d, // the usual ones
    0x4760_8b6c_1315_2cd1, // with the hair looked up in the picture
    0x5cf0_0dc3_9042_edaf, // without hair
    0xb53d_d5ba_ea7a_c7da, // for traced shadows
    0xe6ac_855a_4cdd_b16d, // the trace in the picture alone
    // The lanes of the first slice read a depth each, the other slices' take it.
    0xa3d1_a26a_d0c8_c2cd, // the fog's volume
    // One lane reads the tile's bounds, every lane then tests against them.
    0xdc25_b96c_7c93_b19e, // the tiles of the mask under water
    0xf3b2_feef_e387_1e15, // the same with a look at the bounds
    // One lane, or the first few, set the sums and masks to nothing, then every lane adds its own: one
    // that adds ahead of that is not counted.
    0x01d0_c7a8_cab9_15bd, // the water's packed heights: a block written out
    0x39f0_e9ae_b156_a61c, // the indirect light's probes: which rays go
    0x4946_0c1d_1b5f_afa0, // the skin's tiles
    0x66d8_f8f6_a74f_eddb, // the indirect light's probes: rays put in bins
    0x7f61_193d_2c0e_5f22, // the weather's particles
    0xb9fd_4302_3ccb_ee2e, // where lightning is a point
    0xf8dc_520b_a59c_d5ce, // the water's packed heights: how many on a row
]
