// The entries of `by_hash::HALVES_MEET`: data only, read by the code there (which says what an
// entry means); not part of the translator's identity (`crate::sources`): each program's cache
// key takes what applies to it (`crate::emit::rules_for`).
//
// The title's culling of the scenery very far away (`InstanceCulling:CS_Slod_Batch*`), in groups of
// 64, one console wave. The last group of a batch ends its four lists of objects, one a level of
// detail: lanes 0 to 15 read how many objects the first list holds and put a mark behind each of
// the places left up to the next sixteen, lanes 16 to 31 the second's, and so on; then lanes 0 to 3
// replace the four counts by how many groups of sixteen they make. The console's wave has read all
// four by then and its code has no wait there. In two host waves the first may be ahead: the second
// then reads the smaller number and puts its marks on objects, and up to 15 objects of a level are
// not drawn for a picture. The two meet where the marks are down (the conversion of the count of
// lists the last loop turns by), once a batch.
&[
    (0x038b_dace_6570_bb21, &[0x20d4]), // BatchCullReflect
    (0x1c4b_3c05_47e3_e6fa, &[0x51f8]), // BatchCull
    (0x508b_d37c_5156_bbe2, &[0x20d4]), // BatchNoCull
    (0x651c_3e09_4924_61e5, &[0x29dc]), // BatchCull_ImposterOnly
    (0x6798_8243_e32a_d516, &[0x4af0]), // BatchCull_ValidateInstInv
    (0xa808_75c4_2562_d595, &[0x4af8]), // BatchCull_ValidateInst
]
