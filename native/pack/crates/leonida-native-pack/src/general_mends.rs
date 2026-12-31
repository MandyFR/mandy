// The mends for NVIDIA's cards, or for every card, that are made in whatever program has the fault: told from the program, not by a list of hashes. The name of each, the
// number of the pack since which it is all of that, the kinds of card (`apps/game/src/play.rs`, `SPARED`), its switch in the converter, and the stages it can change.
//
// On NVIDIA's cards the renderer runs a shorter program of its own in the place of some of the pack's (`leonida-native-pc`, `src/render/shorter/list.rs`), and a
// mend made here does not reach those. So each of them says there what it has of these, or why it needs none, and a test asks for that word. Another mend
// in this list, and that test is red until every shorter program of its stages has been looked at. (That a mend gets its line here is seen by its switch, from
// `play.rs`. One without a switch has to be remembered.)
general_mends! {
    // Constants at rows the driver does not know (`emit::mesh_rows_unknown`; those of the root and of the pixel programs since before).
    (Rows, 6, "nvidia-", "LEONIDA_NATIVE_SHADER_MESH_ROWS", [Mesh, Pixel, Quad]),
    // A texture behind a branch only some pixels of a quad take, at the level of the whole quad (`emit::layer_gradients`).
    (Level, 7, "nvidia-", "LEONIDA_NATIVE_LAYER_GRADIENTS", [Pixel, Quad]),
}
