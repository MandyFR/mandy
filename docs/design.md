# Translator rules and their proofs

Each rule that changes the code a translated program runs, when the change cannot alter what the program
computes, is listed here with how that was confirmed. A rule that rests on a measurement names the test, its
head and the hardware it ran on.

| Rule | Switch (default) | Where | Why the result is the same | Confirmed by |
|---|---|---|---|---|
| No `UMin(offset, 0x7fffffc0)` on a raw load or store of 32-bit components through a descriptor heap view, when the access is one dword, or when the code bounds its offset by 2^32 less its width | `LEONIDA_CONSTANTS_CBV` bit `4` (on) | `crates/leonida-shader/src/emit/shader.rs` (`Shader::op`, `Shader::heap_access_bounded`), `bitcode.rs` (`Module::from_heap`, `Module::u32_bound`) | See below | Heap-bounds conformance test, 244 cases (`test/heap-view-bounds` at 3d0d51468), RTX 4070, RTX 4060, WARP; `heap_dwords_lose_their_bound_and_root_views_keep_it` |
| No `UMin(offset, limit)` where the code computes the offset so that it is at most the limit already | `LEONIDA_CONSTANTS_CBV` bit `2` (on) | `shader.rs` (`Shader::op`), `bitcode.rs` (`Module::u32_bound`) | `UMin(x, limit)` is `x` for every `x` at most `limit`: the same value on every host, root views included | `offsets_the_code_bounds`, `bounds_left_out_only_where_the_code_bounds_the_offset` |
| The legacy product (`v_mul_legacy_f32`, `v_mac_legacy_f32`, `v_mad_legacy_f32`) as the plain product where the factors prove it exact | `LEONIDA_LEGACY_MUL` (on) | `crates/leonida-shader/src/emit/lmul.rs`, `lower.rs` (`Lower::legacy_mul`, `legacy_product_in`, `plain_product`) | A positive normal constant times a factor never -0 nor a negative denormal, or two finite factors never below +0 and never denormal, or two factors never ±0 nor a denormal (`bitcode.rs` `FloatSign::away`): the zero test cannot change the result. With one factor never ±0 nor a denormal, that factor's compare is left out: it never holds, flushed or not. Those facts hold on every host: none is taken through `FMax`/`FMin` of an operand that may be a NaN, where hosts differ (D3D gives the other operand, Vulkan's GLSL.std.450 `FMax`/`FMin` are undefined) | `legacy_mul_tests` in `lower.rs` (both forms on the CPU over ±0, denormals, infinities and NaNs; `the_instructions_taken_as_away_from_zero_never_give_zero_nor_a_denormal` runs the forms taken as never ±0, and those not taken, on hosts that round adds three ways, flush denormals or not, and give the other operand, the NaN or +0 for a NaN in a maximum; `the_emitted_product_tests_the_factors_that_can_be_zero_and_gives_the_whole_tests_bits` runs the emitted products against the whole test there); the GPU test `computed_operands_never_zero_run_as_the_old_forms` in `buffer_tests.rs` (both forms beside values the program computes never ±0 nor a denormal, an overflow to +∞ among them, over ±0, denormals, infinities and NaNs; RTX 3090 and WARP, both flushing f32 denormal results); the whole book, main 109ab0267 against the change on it (8a3688259), with the wrap, the order of ±0 left out and the legacy product's rule for factors never ±0 together (the 19,059 programs one RTX 3090 run recorded, translated for an NVIDIA host and validated by dxil.dll): 19,054 translated, 18,938 accepted and 116 rejected, the same programs before and after; instructions -2.87 %, 17,014 programs change, none grows |
| The offset through a raw view that begins early, `off + shift` or `off` where the sum passes 2^32, as `UMax(off + shift, off)` (was a compare and a select) | none | `lower.rs` (`shifted_in`), `bitcode/opt.rs` (`FOLD`: `UMax`, `UMin`; the `UMin` fold of two constants also takes the bound `shader.rs` `Shader::heap_handle` puts on an index) | Where the sum passes 2^32 it wraps to `off + shift - 2^32`, below `off`, and the maximum is `off`; otherwise the sum is at least `off`. The same offset for every `off` and `shift`. An offset that is 0 gives the shift, which never passes 2^32: the constant 0 in `shifted_in`, one that folds to 0 in the clean-up (`UMax(x, 0) = x`), where the compare and select folded away before. The `UMin` of two constants also folds the bound `Shader::heap_handle` puts on a view's or sampler's index, `UMin(index, limit)`, where the index is a constant: to the value the instruction gives | `shifted_tests` in `lower.rs` (both forms run on the CPU at the edges of every shift the host's tables hold and beyond, up to 2^32 - 1; `Module::u32_bound` takes the same bound for both, so `Shader::op` bounds the access as before; an offset of 0 takes no maximum); `unsigned_maxima_and_minima_fold_with_constants_and_identities` and `the_bound_of_a_heap_handle_at_a_constant_index_folds_to_the_value_it_gives` in `opt.rs`; the whole book, main 109ab0267 against the change on it (8a3688259), with the wrap, the order of ±0 left out and the legacy product's rule for factors never ±0 together (the 19,059 programs one RTX 3090 run recorded, translated for an NVIDIA host and validated by dxil.dll): 19,054 translated, 18,938 accepted and 116 rejected, the same programs before and after; instructions -2.87 %, 17,014 programs change, none grows |
| No order of ±0 after `FMax`/`FMin` (`v_max_f32`, `v_min_f32`, `v_max3_f32`, `v_min3_f32`; the f16 and packed forms read their operands through `legacyF16ToF32` and keep it) when an operand is a constant other than ±0, or (with `LEONIDA_LEGACY_MUL` on) a value never ±0 nor a denormal | none for constants; `LEONIDA_LEGACY_MUL` (on) for values | `lower.rs` (`max_min_in`, `never_zero_bits`), `bitcode.rs` (`Module::float_sign`) | The order replaces the op's result only when the magnitude bits of both operands are 0, which such an operand never has. It tests the operands' bits, not the result: the result is the op's, whatever the host's `FMax`/`FMin` give for a NaN | `max_min_tests` in `lower.rs` (both forms run on the CPU beside every special constant, on hosts that flush or not and give the other operand, the NaN or +0 for a NaN); the facts tests of the legacy product above; the GPU test `computed_operands_never_zero_run_as_the_old_forms` in `buffer_tests.rs` (both forms beside values the program computes never ±0 nor a denormal, an overflow to +∞ among them, over ±0, denormals, infinities and NaNs; RTX 3090 and WARP, both flushing f32 denormal results); the whole book, main 109ab0267 against the change on it (8a3688259), with the wrap, the order of ±0 left out and the legacy product's rule for factors never ±0 together (the 19,059 programs one RTX 3090 run recorded, translated for an NVIDIA host and validated by dxil.dll): 19,054 translated, 18,938 accepted and 116 rejected, the same programs before and after; instructions -2.87 %, 17,014 programs change, none grows |
| A console wave64 program run as two host waves of 32 in groups of more than 32 threads exchanges between its halves through two banks of exchange dwords taken in turn, with one group barrier an exchange instead of two | `LEONIDA_PINGPONG_EXCHANGE` (on; `0` turns it off) | `crates/leonida-shader/src/emit/lower.rs` (`Lower::exchange_bank`, `Lower::exchange_halves`, the `v_readlane_b32` exchange), `bitcode.rs` (`Module::ping_pong_exchanges`) | The barrier left out kept an exchange's stores from overtaking a slower thread's loads of the one before. With the bank alternating at every exchange on every path (a join where edges meet, loop headers included), two exchanges of the same bank have one of the other bank between them, whose barrier after its stores every thread passes only once it has read the earlier one: the same order. Every writer of the exchange dwords takes its bank; the stripped forms' and batched lane reads' dwords keep both barriers. The invariant it rests on, which the one-bank form already needs for its barriers to pair up: the two host waves of a console wave pass the same sequence of barriers (so they take the same bank at each exchange), and the console waves of a group take the same number of exchanges between two meetings. A block that is the test of a loop each lane leaves on its own counts among those every lane runs (`all`, where exchanges are made; `own_loop_tests` takes such blocks out only for the LDS accesses' barriers, `lower.rs` before `lds_meetings`), yet the two host waves may pass it a different number of times: a program with an exchange in such a block is lowered again whole with one bank and both barriers (`Stop::OneBank`), byte for byte as with the switch off, and so is one whose loops cannot be told (an indirect exit) | `ping_pong_exchanges_alternate_banks_on_every_path_and_drop_trailing_barriers` (`bitcode.rs`, banks along paths through a loop on the CPU); `pingpong_exchange_leaves_out_one_barrier_an_exchange_and_reads_the_same_lanes` and the loop, diamond, nested-loop, split-exchange and entry-loop cases beside it (`bitcode.rs`, banks along paths on the CPU); `pingpong_exchange_leaves_out_one_barrier_an_exchange_and_stores_the_same_bits` (`buffer_tests.rs`, hand-written GFX10 code in groups of 128: two lane reads across halves, a mask read as a number, a lane read in a loop of three; 64 groups 8 times, every thread's result as the CPU model and bit for bit the same off and on, RTX 4070 Laptop; WARP refuses this form's pipeline, switch off as on); `pingpong_exchange_falls_back_to_one_bank_where_the_second_does_not_fit` (byte for byte the switch off); `pingpong_exchange_keeps_one_bank_for_an_exchange_in_a_loop_each_lane_leaves` (a lane read in such a loop's test: nothing left out, byte for byte the switch off). In the game, 4K, DLSS Performance, ray tracing, ABBA: +3.4 % fps on an RTX 4070 Laptop; on an RTX 3090 +0.3 % fps, the slowest 10 % of frames +2.4 %, p99 -0.2 ms; the picture the same on both (captures by arm, no defect) |
| One raw load of two to four dwords for adjacent one-dword raw loads, where the code proves the first dword's byte on four bytes and the last one below 2^32; for that proof, the host's bounds on a view's shift (at most `0xfc`) and on a list entry's offset in the heap view (below 2^30) stated in the code | `LEONIDA_CONSTANTS_CBV` bit `8` (on) | `crates/leonida-shader/src/emit/bitcode/groups.rs` (`Module::group_raw_loads`), `shader.rs` (`Shader::finish`, `SHIFT_MASK`, `IN_HEAP_UNITS`), `lower.rs` (`Lower::shift_at`, `Lower::in_heap`) | See below | `groups::tests` (CPU); `a_table_view_s_fixed_dwords_are_read_in_fours_with_bit_8`, `a_heap_view_s_dwords_are_read_as_one_past_its_shift_with_bit_8` (emitted DXIL, validated by `dxil.dll`); `leonida-gpu` `every_view_shift_the_host_writes_keeps_its_bits_through_the_translator_s_mask`, `every_heap_view_offset_the_host_names_keeps_its_bits_through_the_translator_s_mask`; GPU test `groups_read_what_their_dwords_read_including_across_a_view_s_end` (RTX 3090, driver 621.40; WARP); in the game, A B B A runs on an RTX 3090 and an RTX 5070 Ti ("Bit 8", point 6) |
| A table's constants read at fixed offsets in their first 32 KiB, of an entry all lanes share, through constant buffer views | `LEONIDA_CONSTANTS_CBV` bit `1` (on) | `lower.rs` (`Lower::table_constants`, `Lower::table_row`), `leonida-gpu` `descriptor/host.rs` (`HostHeap::window_whole`), `draw.rs` (`table_constants`), `barriers.rs` (`Read::widen_with`, `buffer_wait`), `list.rs` (`barrier`) | The row lies whole in a 64 KiB window the host makes only where all of it shows (constants are named in the heap view only there), or in the constant buffer view behind the constants' single slot, which has the raw view's bytes: the same bytes as the raw view. (An entry named as constants whose record is another view reads zeros there instead: see "Bit 1: an entry named as constants whose record is another view" below.) The constant cache is ordered after writes as the raw read is: every title entry kept as a global barrier (a buffer entry, and the global barrier of a depth texture with a colour twin) whose AccessAfter has SHADER_RESOURCE behind a sync D3D12 allows CONSTANT_BUFFER with (NON_PIXEL_SHADING included, by aggregation) also names CONSTANT_BUFFER, an entry outside the title's mappings or a pair no global barrier takes names every access, a title legacy barrier on a buffer gets a barrier of every access beside its UAV barrier, a copy on the card in a title list is followed by a barrier to every access (`Wait::CopyAfter`), and the fed heap's copies run in ExecuteCommandLists calls of the copy queue that the submission's queue waits for. (Entries with SyncBefore or SyncAfter NONE are dropped, for raw reads as for these.) | `constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets`, `shader_resource_reads_behind_every_shading_sync_are_constant_buffer_reads_with_bit_1`, `a_legacy_buffer_barrier_orders_constant_buffer_reads_with_bit_1`; GPU test `constants_are_the_same_raw_and_through_constant_buffer_views`; device test `shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device` (ignored); in the game, the picture identical with and without the bit on an RTX 4070, an RTX 3090, an RTX 5070 Ti and an RTX 5090 |
| The console's 16-bit vertex and mesh outputs kept two per dword (one u32 component per console dword), the pixel interpolating each 16-bit value itself | `LEONIDA_HALF_PAIRS` (on by default on an NVIDIA card outside Wine or Proton, off elsewhere) | `crates/leonida-shader/src/emit/hpairs.rs`, `lower.rs` (`Lower::pair_half`, `packed_layout`), `leonida-gpu` `pipeline/host.rs` (`stage_forms`) | A flat dword is the producer's bits, stored and loaded as they are (bit-exact: even a signalling NaN, which the 32-bit path quiets). An interpolated value takes the same widening (`legacyF16ToF32`), the same weights (`SV_Barycentrics` of the read's own mode) and the same rounding to 16 bits as the host's interpolation, so it is within one f16 ulp of it, and the same value where the driver's barycentrics are the weights its interpolation takes. It rests on the driver: see below | `hpairs_tests.rs` (signatures, stores, loads, which parameters pack, the pixel cost, the translations and the barycentrics off checked by shape (signatures; barycentrics modes and refusals), their bytes compared once with an earlier parent's); GPU tests through a vertex and a mesh program on an RTX 3090 and WARP (flat dwords bit-exact, interpolated values the same as off in three modes, quad differences, a replaced pixel linking with its producer unpacked, a replaced vertex or mesh program linking with its pixel unpacked, a rectangle list, a line list and a point list drawn as off); book test `tests/half_pairs_book.rs` (every program of the title's book, see below) |
| A branch on the negation of an i1 condition (`br (xor c, true), a, b`, the constant on either side) branches on the condition with its two ways exchanged (`br c, b, a`); negations of negations cancel. A branch whose two ways are one block is left as it is, and a negation something else reads stays for it | `LEONIDA_SHADER_OPT` bit `2`, `FOLD` (on) | `crates/leonida-shader/src/emit/bitcode/opt.rs` (`Module::branch_on_plain_conditions`, `Module::negation_of`) | `xor c, true` is 1 exactly where `c` is 0, so the branch takes the same way for every input; the joins name the branching block, not which way it took. The change is for AMD's compiler: with the negated form, the shadow tile classifier (`9991e29feaa26e3e`) lost the scene's direct sunlight on an RX 7800 XT | Another project's measurement on an RX 7800 XT (December 2026 driver); not measured here, for want of an AMD card. Tests: `a_branch_on_a_negation_branches_on_the_condition_its_ways_exchanged`, `two_negations_of_a_branch_condition_cancel`, `a_negation_read_elsewhere_stays_for_its_reader`, `a_branch_with_one_way_or_no_negation_is_left_as_it_is` (`opt.rs`). On every host: it changes the translation, and so the cache key, of every program with such a branch |
| In the vectorized decal resolve (`c4183d3cbee28e8e`), `v_rcp_f32` gives 0 for a zero or non-finite input or quotient only at three machine offsets (`0x33c`, `0x2e64`, `0x2ed0`); its other 12 reciprocals are the plain `1/x` again, and its `v_rsq_f32`/`v_sqrt_f32` keep their guard (level 1) | none (a fix, always on) | `crates/leonida-shader/src/emit/by_hash.rs` (`DECAL_GUARDED_RECIPROCALS`, `DECAL_FINITE_MATH`), `lower.rs` (`v_rcp_f32`) | Those 12 are the console's own IEEE reciprocals, the decal mask ramps: their infinite slope at a zero width saturates the mask as on the console. Guarding them too (the earlier level 2) made those slopes 0 and cut the decals out. The three sites kept are the reciprocals whose non-finite result can reach the colour as NaN. | `emit::buffer_tests::decal_reciprocal_guard_only_at_listed_offsets` (hand-written words: only the listed offsets are guarded, the rsq/sqrt level guards no reciprocal); the program's 15 reciprocal sites and the three guarded ones were counted in its DXIL by the port this comes from (`docs/credits.md`); not yet seen in game here |
| In the water's temporal resolve (`9a33a94e28209a2f`), the ten radiance reads of its two five-tap fallback searches (machine offsets `0x12244` to `0x12594`) read the ray ID view at the same texel and level and give black where its bit 29 (no ray) is set; the ID view's own reads stay unsigned loads | none (a fix, always on) | `crates/leonida-shader/src/emit/by_hash.rs` (`RAY_CHECKED_TAPS`), `lower.rs` (`Lower::ray_written`, the `image_load` lowering) | Not the same result, on purpose: the program's centre and depth-guided taps already mask bit 29 before they take a radiance texel, and only these ten took it unchecked. A texel no ray wrote holds what another pass left in that memory, which showed as light fringes along the water at night; it is now skipped as the checked taps skip it. Only the listed offsets, only when the radiance view is the table's dword 104 and the program declares the ID view (dword 48 of the same table, 8 dwords) | `emit::lower::int_image_load_tests::ray_checked_taps_read_the_ray_id_at_listed_offsets_only` (hand-written words: the ID read and its bit at a listed offset only, not for another offset, another radiance view or an undeclared ID view), `emit::by_hash::tests::ray_checked_taps_name_ten_loads_of_one_program` (the table and its digest record); the ten offsets and the two views were read from the program's disassembly by the port this comes from (`docs/credits.md`), the same build on both sides; not yet seen in game here |
| A cube sampled with explicit gradients (`image_sample_d`, `image_sample_d_cl` of `dim:SQ_RSRC_IMG_CUBE`) is sampled by gradients (`sampleGrad`), the console's two face gradients made changes of the direction in the plane of the face (`u`, `v` change by twice `ds`, `dt`; the face's own axis does not change), with the `_cl` clamp as `sampleGrad`'s; off, the level is `log2` of the longer gradient times the face width (`sampleLevel`) | `LEONIDA_CUBE_GRAD_SAMPLE` (off; `1` turns it on) | `crates/leonida-shader/src/emit/lower.rs` (`cube_grad_sample`, `cube_face_gradient_in`, the `image_sample_d` lowering), `by_hash.rs` (`rules_for`, `cube_grads_keyed`), `gfx10/mod.rs` (`CodeFeatures::cube_grads`) | Not the same result, on purpose: closer to the console's. The console's gradients are those of its face coordinates `s`, `t` in 1..2 (`cube_direction_in`: `u = 2s - 3`), a face one unit wide. The direction made from them has its major coordinate ±1 and the change no part along it, so the host's projection to the face (`(sc / \|ma\| + 1) / 2`, D3D and Vulkan alike) gives back the console's `ds`, `dt` on the same face. The host's sampler then picks the level from both gradients (anisotropy) with the sampler's bias, its own rounding and the `_cl` clamp, all of which the `sampleLevel` form lost. Hypothesis, not measured: the console's own level for these samples; Mesa's ACO computes cube gradients in the same face units (not read locally) | `cube_grad_tests` in `lower.rs` (the emitted direction and gradient run on the CPU for the six faces: the host's face, face coordinates and their changes are the console's, exactly; the gradient is the change of the direction itself; the lowering takes `sampleGrad` only with the switch on), `scan_features_detects_bvh_perm_movrel_and_backward_branch_fail_closed` (`gfx10/mod.rs`), `the_cube_gradient_switch_keys_only_the_programs_it_changes` (`by_hash.rs`). Corpus count (`dxbc/disasm`, 26,503 programs): 29 programs sample a cube with gradients (52 `image_sample_d`, 248 `image_sample_d_cl`), none with `a16`; no `image_sample_c*` of a cube. Not yet seen in game |
| A sample of the console's 2D array dimension reads a cube array in the six programs `by_hash::CUBE_ARRAYS` names (the far lamps' point and capsule lights: on surfaces, in mist, under water): the third coordinate is the face plus 8 times the slice, parted into the face, which gives the direction, and the slice, the fourth coordinate | `LEONIDA_CUBE_ARRAYS` (on; `0` leaves the 2D array) | `crates/leonida-shader/src/emit/lower.rs` (`array_kind`, `cube_face_and_slice_in`), `by_hash.rs` (`CUBE_ARRAYS`, `rules_for`), `by_hash/cube_arrays.rs` | Not the same result, on purpose. The console has one image dimension for a 2D array and a cube array, so the code does not tell them apart: the programs are named by hash. Each works the face out with `v_cubeid` and adds 8 times a lamp's profile number, and the title binds a cube array's view; a 2D array's handle on such a view gave black | `a_cube_arrays_operand_is_its_face_and_its_slice` (run on the CPU: six faces, slices up to 341), `a_sampled_array_is_a_cube_array_only_by_hash` (`lower.rs`), `cube_arrays_name_the_far_lamps_only` (`by_hash.rs`). Over the title's 19,071 programs, translated for an NVIDIA card in each float mode and validated: only these six come out otherwise, none is lost (0 not translated, the validator refuses the same 70 with and without), and one program in eight is, with the switch off, byte for byte what the translator gave before. Not yet seen in game |
| Every point sample (`image_sample`, `_o`, `_cl`, `_l`, `_lz`, `_lz_o`, `_b`, `_b_cl`, `_c`, `_c_cl`, `_c_lz`, `_d`, `_d_cl`; not gathers, cubes or unnormalized coordinates) through an immediate sampler whose truncation bit is clear (`SQ_IMG_SAMP` word 0, bit 27) and whose filters are point (word 2: magnification and minification bits 20-23 zero, mip filter bits 26-27 none or point) moves its spatial coordinates up by 1/512 of a texel of the level it reads: `_l`/`_lz`/`_c_lz` at the level they name (as `by_hash::ROUNDED_POINT_SAMPLES` always does for its program), an implicit-level sample of a pixel program at the level `calculateLOD` (unclamped) gives plus the sampler's bias and clamps, the others at the finest level the sampler's clamp allows. A heap sampler is not known at translation and is left as it is | `LEONIDA_POINT_ROUNDING` (off) | `crates/leonida-shader/src/emit/lower.rs` (`point_rounds`, `Lower::image`), `emit/point_round.rs` (the switch, the count at key time, `keyed`), `emit/by_hash.rs` (`rules_for`) | Not the same result: the console's. With the bit clear the console takes a point sample at the texel its scaled coordinate rounds to on a 1/256-texel grid (read back on PC RDNA2, `by_hash::ROUNDED_POINT_SAMPLES`; the console's own grid is not measured), D3D12 hosts truncate, so a coordinate up to 1/512 texel below an edge reads the texel before. Half the grid brings those to the edge and moves no other coordinate across one. A level finer than the one read gives a smaller move, never a larger one, so the levels taken as the finest only under-correct. Off, the DXIL is the one before (the listed program's `_l`/`_lz` only); on, only the keys of the programs with such samples change | Hand-written lowering tests in `lower.rs` (`a_rounding_point_sampler_moves_its_samples_only_with_the_switch`, `truncating_linear_and_unnormalized_samples_are_not_moved`, `levels_of_a_rounding_point_sampler_are_bounded_by_the_view`, `the_key_time_count_finds_the_samples_the_lowering_moves`) and `point_round.rs`; the count over the whole work folder (`point_round::tests::corpus_count`, 26,503 containers, 195 that do not build or trace): 4,624 programs, 21,832 samples (`image_sample_lz` 18,366, `_l` 1,415, `image_sample` 1,306, `_b` 714, `_o` 31). No GPU test of the console's grid beyond the one listed program; the bit's meaning is from this project's sampler decoding (`emit/sampler.rs`, `point_rounds`), not checked against Mesa or LLVM here (neither is on the machine it was written on). Hypothesis until an in-game A/B |
| A ray query's committed hit getters (`CommittedInstanceIndex`, `CommittedInstanceID`, `CommittedInstanceContributionToHitGroupIndex`, `CommittedGeometryIndex`, `CommittedPrimitiveIndex`, `CommittedTriangleFrontFace`, `CommittedTriangleBarycentrics`, `CommittedObjectToWorld3x4`) are read in a block that only a committed triangle hit (status 1) enters, on every host with ray queries; a lane that missed takes at the join the values the select behind them gave it before (0, false, its entry registers) | `LEONIDA_RT_COMMITTED_GUARD` (on) | `crates/leonida-shader/src/emit/sites.rs` (`committed_guard`, `committed_guard_everywhere`), `emit/rayquery.rs` (`ray_committed`, the site walk's join), `emit/by_hash.rs` (`rules_for`: `committed_guard` in the key of the programs with a site) | The same outputs: on a miss every one of those values was selected away behind the read (`Meaning::Hit`, `CommittedTOrEntry`, `HitKind`, `BaryI`/`BaryJ` take the entry register, the fields 0). DXR defines those getters only on a committed hit, so the unguarded read is outside the specification whatever the select does after. The guard is the one Intel cards already had (`set_host_rt`), now on every host. Off, the DXIL is the one before on non-Intel hosts | `sites.rs` (`the_committed_guard_switch_is_on_unless_turned_off`, `the_committed_guard_follows_the_switch_on_every_host`). The guarded lowering itself ran on Intel cards before. No GPU test on NVIDIA or AMD and no corpus count yet: in-game A/B of the reflections and the translation counts before and after to do |
| In the replacement shaders (`shaders/replace/`, 13 sources, 38 sites: `02737aba304c298a`, `306e8053bb5c7b83`, `3592426e3e9142d8`, `36f04a4ed0ad1d9b`, `3adb6fc86da11a5b`, `3d121c93c7f9a057`, `9ac4b1d124bf5473`, `a1b20bc47e3c9597`, `a74a0746279f960d`, `aeb93e0888250bd3`, `b58eb3ca6ee46427`, `be59cd593738e557`, `f22a76fcb967ee59`), a ray query's committed hit getters (`CommittedInstanceIndex`, `CommittedInstanceContributionToHitGroupIndex`, `CommittedGeometryIndex`, `CommittedPrimitiveIndex`, `CommittedTriangleFrontFace`, `CommittedTriangleBarycentrics`) are read in a `[branch] if` block that only a committed triangle hit enters; `CommittedStatus` and `CommittedRayT` stay where they were; a miss takes the value the select behind the read gave it before (the else block's 0/false, the variable's initial value) | `LEONIDA_HLSL_COMMITTED_GUARD` (on) | the sources' `#if LEONIDA_HLSL_COMMITTED_GUARD` blocks (the old lines under `#else`), `apps/leonida/build.rs` (`committed_guarded`: the `committed-unguarded/` build with it defined 0), `crates/leonida-gpu/src/shader_replace.rs` (`committed_guard`, `pick_guard_variant`, the variant folders in `folder_identity`) | The same outputs on a hit; on a miss every value moved into the block was selected away after the read, or (`a1b20bc47e3c9597`) keeps its initial 0 and is read after only behind the hit test (`0u != _4297`, `site1_`/`site3_contribution`, `_geometry`). DXR defines those getters only on a committed hit | Every read of those getters in the 65 sources that use ray queries was walked to its enclosing conditions: 218 reads at 38 sites were outside a committed-hit block before, 0 after; every later use of a value moved into a block was checked to sit behind its hit select or test. The 13 sources compile with dxc 10.0.26100 (`-O3`, both heap sizes) guarded and unguarded; the unguarded containers are byte-identical to those of the sources before the change. `shader_replace.rs` (`the_committed_guard_switch_is_on_unless_turned_off`, `the_unguarded_build_is_taken_only_with_the_guard_off`). No GPU A/B here: an in-game A/B of the reflections and shadows is still to do |
| In the temporal resolve of the indirect light (`34fb51b8a0312e82`, `2fc5d11ece80c884`), a pixel whose history is shorter than four frames takes the diffuse light of this frame from its neighbourhood: its own and that of twelve pixels at most two away, each by its distance from the pixel's plane (none from 0.5% of the depth or 10 cm on) and by its normal (none from 41 degrees on, the history's own bound), none of another class of material, beside the picture as drawn or in a tile left out; mixed with its own by 1, 2/3 and 1/3 for one, two and three frames | `LEONIDA_STEADY_AMBIENT` (on) | the `#if LEONIDA_STEADY_AMBIENT` blocks of `screen_probes_resolve.hlsli` (`light_beside`), which both include, `crates/leonida-gpu/src/title_forms.rs`, `apps/leonida/build.rs` (`has_switch`: the `title-ambient/` build with it 0), `crates/leonida-gpu/src/shader_replace.rs` (`steady`, `pick_title_form`) | Not the console's picture, on purpose. The final gather (`2dc364df5d3278b8`, `940c2635dc1312f4`) moves each pixel's place among the screen probes by a noise and picks four of them by chance; the resolve averages that over its history, and cuts the history where depth, normal or class differ, where what hides the light at the pixel changes and where the probe says that its light does. Under a moving car the draw is then seen as it is, on the console too. The length of the history, what is kept of it and every other output are unchanged | `tools/shader-replace/ambient.py` and its test run the source's own text on a made-up picture: with one frame the grain falls to 27% of what it is without, with two to 37%, with three to 51%, with eight to 86%, the mean stays within the draw's own spread; with four frames or more the pixel's light is the same number; no light crosses between a road, a kerb of 15 cm and a car's side at any distance. The two compiled programs, run by an interpreter on 3 600 pixels of made-up data: 728 with four frames or more, the same bytes in every output; 2 568 with fewer, no other output than the diffuse light differs, nothing read beside the picture. Without it `2fc5d11ece80c884` gives what its translation does on the same 3 600 pixels: the same history in each, the light to 5e-7. In the game, on an RTX 4070 in overcast weather behind a moving car, with `34fb51b8a0312e82` drawing: 18.0% of the pixels were specks without and 0.3% with it, and in a second place 2.3% to 2.6% and 0.02% to 0.4%; they are as many with the title's own translation. Up to 60 loads in a pixel with a short history; its time was not measured. Four more programs do this work and have no replacement, so none of this: `5053352ac4370ca1` and `2bed88a03a2f5558` where every other pixel is drawn, whose light would have to be filled in first, and `cf76630573822d04` and `3b4f6eb5edb79848` for the checkerboard picture, three times as long. None of our logs has any of them, nor `2fc5d11ece80c884`: with the PS5 Pro preset (`global_illumination_quality` high) too it is `34fb51b8a0312e82`, once a frame, 0.65 ms on that card. It stays on under Ray Reconstruction, which is turned on while the game runs and the program is chosen at the start; whether that network had rather have the draws as they are was not measured |
| A ray query's committed triangle corners read from the host's copy of the bottom level's positions (`Field::TriangleVertex` 0, 3, 6, `Lower::committed_corners`) that make no normal - a corner not finite, or the program's normal (p - q) x (r - q) of squared length 1e-30 or less, not finite or NaN - are replaced by the stand-in corners a hit without a copy gets (`Lower::synthetic_triangle`: a unit right triangle square to the ray, facing its origin); where the ray's object-space direction has no length or is not finite, the stand-in is the triangle of the direction +z with or without the switch (the basis of a zero unit vector is +z's; `unit_or_axis` changes the emitted code, not its result) | `LEONIDA_RT_DEGENERATE_NORMAL` (off) | `crates/leonida-shader/src/emit/rayquery.rs` (`real_triangle_valid`, `guard_corners`, `unit_or_axis`), `emit/sites.rs` (`degenerate_normal`, `gives_corners`), `emit/by_hash.rs` (`rules_for`, `degenerate_normal_keyed`), `leonida-gpu` `shader_cache.rs` (the log line) | Not the console's: a guard of the copy. The reflection programs normalize that normal with `v_rsq`; a triangle of no area (or a corner the copy holds as inf/NaN) gives `rsq(0)` = inf and a normal of inf/NaN, a white pixel. The stand-in keeps a finite normal facing the ray. A copy that is stale but not degenerate is not caught. Off, the DXIL is the one before; on, only the keys of the programs whose sites give the corners (`Site::extended_fields`) change | Hand-written tests in `rayquery.rs` (`degenerate_corners_take_the_stand_in_only_with_the_switch`: nothing emitted off; on, a triangle with a normal kept, collinear, repeated, zero, inf, NaN and 1e-16-sized ones replaced; `a_direction_of_no_length_takes_an_axis_only_with_the_switch`; `the_stand_in_triangle_faces_the_ray_origin`: such a direction gives the +z triangle, never three zero corners; `the_programs_that_give_corners_are_found`) and `by_hash.rs` (`the_degenerate_normal_switch_keys_only_the_programs_it_changes`). No GPU test and no count of the replaced triangles (a release build binds no buffer a translated program could count them in: the ray-query counters, `SLOT_RT_COUNTS`, are diagnostics builds' only). Hypothesis that it removes the white specks of the reflection pass (skipping that pass removes them) until an in-game A/B |
| A ray query's committed triangle corners (`Field::TriangleVertex` 0, 3, 6, `Lower::committed_corners`) are always the stand-in corners of a hit without a copy (`Lower::synthetic_triangle`), never those read from the host's copy of the bottom level's positions; nothing is read from the copy | `LEONIDA_RT_STAND_IN_CORNERS` (off) | `crates/leonida-shader/src/emit/rayquery.rs` (`committed_corners`), `emit/sites.rs` (`stand_in_corners`, `gives_corners`), `emit/by_hash.rs` (`rules_for`, `stand_in_corners_keyed`), `leonida-gpu` `shader_cache.rs` (the log line) | Not the console's, on purpose: a diagnostic. The reflection programs take the hit's normal from these corners; with every corner the stand-in's, that normal is the ray's own reversed, finite whatever the copy holds. An artifact that stays with it on does not come from the copy's corners (a stale copy, a wrong triangle or non-finite positions in it); one that goes does. Off, the DXIL is the one before; on, only the keys of the programs whose sites give the corners (`Site::extended_fields`) change | `by_hash.rs` (`the_stand_in_corners_switch_keys_only_the_programs_it_changes`), `rayquery.rs` (`the_stand_in_triangle_faces_the_ray_origin`, `the_programs_that_give_corners_are_found`). No GPU test. For an in-game A/B only |
| On NVIDIA, a list word a stage of a draw reads through a root constant buffer is read at its row plus the zero the host puts in the root constants (`USER_ZERO`), as that stage's user data is | none: with `LEONIDA_ROOT_TABLES_PIXEL` and `LEONIDA_ROOT_TABLES_DRAWS` | `crates/leonida-shader/src/emit/lower.rs` (`unknown_row`) | The zero changes no row. Without it the row is known when the pipeline is made, and that driver may give a draw the value an earlier draw had at a known row of a buffer in the root (`crates/leonida-shader/src/emit/shader.rs`, `USER_ZERO`): seen with root constants, and by another port with these buffers. | `the_rows_of_lists_in_a_draws_root_add_the_host_zero` |
| The lists of a draw's tables read through constant buffers in the root, where the code fixes the place | `LEONIDA_ROOT_TABLES_DRAWS` (`0`; `1`, `2`) | `crates/leonida-shader/src/emit/shader.rs` (`root_lists`), `emit/mod.rs` (`past_share`) | The same words at the same bytes, by another way of reading: the host copies the list as before, on 256 bytes, and sets its address. Two stages share the 64 dwords of a root signature: a pixel program that would take more than 36 of them, or a first stage more than 28, is translated again with its lists read as before. | `the_stages_that_read_their_lists_through_the_root`, `the_levels_of_the_draws_switch` |
| In a compute program, instructions that only serve one side of selects of one condition run behind a branch | `LEONIDA_WORK_GATES` (off) | `crates/leonida-shader/src/emit/bitcode/opt/gates.rs` | Only arithmetic, constants and reads that choose their own level of detail move, down to the selects of their own block and over no write, barrier, wave or quad operation; each is read by nothing else. Where the condition is not alike in the wave the branch asks whether it holds in some lane and the selects stay, so a lane it does not hold in keeps its other side. | The tests of `gates.rs` |
| A compute program that reads 64 rows or more of its root constants names the rows, where it added the row the constants begin at | `LEONIDA_NAMED_CONSTANTS` (on on NVIDIA, off elsewhere) | `crates/leonida-shader/src/emit/lower.rs` (`select_root_constants`, `root_rows`), `crates/leonida-gpu/src/draw.rs` (`root_lists`, `view_constants`) | The host gives such a program the address of the constants themselves where they lie on 256 bytes, else that of a copy of them made for the list as a replacement's constants are: row `n` is the same bytes as row `first + n` was. A view of no constants reads the same zeros. | `constants_are_the_same_at_rows_the_code_names` (the three forms give the same dwords on an RTX 4070 Laptop and on WARP), `a_program_of_many_constant_rows_names_them`, `a_kept_translation_says_whether_its_constants_rows_are_named` |
| A wave sum behind a loop each lane leaves on its own is the wave's own operation behind a wait of the whole group, where every thread's value went through group memory | `LEONIDA_WAVE_SCANS` (on on NVIDIA, off elsewhere) | `crates/leonida-shader/src/emit/lower.rs` (`shape`), `emit/passes.rs` (`wave_scans`) | The same operation over the same lanes, once the lanes of a wave go on together. That they do behind a group's barrier is what the card does, not what D3D promises: measured, not proved, so on only where it was measured. | `a_wave_sum_behind_a_loop_is_the_same_by_the_waves_own_operation`; a test of nine sums behind loops of random length over 40,000 groups, 30 times (RTX 4070 Laptop: 0 wrong of 76.8 million values). Another port's players run it (`docs/credits.md`) |
| In the reflections' temporal resolves that keep a cache of texels in LDS (`71883e40620a567a`, `34992f2b65a789a5`, `0ffd3b911e35e7d0`, `6547aeeef562cc81`, `cdaa46da629ca631`), the cache has 16 entries a column in place of 8, filled in three passes of the title's loop in place of one, the samples' positions behind the colours, in 4,608 bytes of LDS | none (a fix, always on) | `crates/leonida-shader/src/emit/by_hash/code.rs`, `by_hash/lds_bytes.rs` | The same result where the reflections are traced on half the grid: a group of 8 x 8 pixels reads the texels 0 to 7 of its cache along each axis, which either layout holds. Not the same on the full grid (F1's `full_reflections`, or the level above the console's), on purpose: the group reads the texels 0 to 11, and with 8 entries a column the pixels of its last two columns read entries nothing wrote and those of its last two rows another texel's (dark lines every 8 pixels of the render). | Every word replaced compared with the title's code, and every `ds_*` instruction of the three last programs accounted for (kept outside the repository); `the_other_resolves_have_the_same_cache`, `every_texel_a_group_reads_has_an_entry_of_its_own`, `the_cache_fits_its_lds` (`crates/leonida-shader/tests/reflection_cache.rs`). Shader cache impact: those three programs. Not yet seen in the game: five sessions of play at the console's settings bound the first two and none of the three last. |

To bisect a difference in a title between a build without the wrap of shifted views, the order of ±0 left
out and the legacy product's rule for factors never ±0 (the rows above) and a build with them: the wrap, the
order left out beside a constant and the `UMax`/`UMin` folds have no switch, and `LEONIDA_LEGACY_MUL=0` turns off
the legacy product rules and the facts the order of zeros reads, the older plain-product rules with them. So
the two builds both at `LEONIDA_LEGACY_MUL=0` differ by the wrap, the order beside constants and the folds
alone. Each build's default against its own `=0` gives the rest, the legacy product rules and those facts
(the newer build's difference less the older one's). Each run needs its own shader cache, warmed: the switch
is part of every program's key (`lmul::keyed`).

Measured with an A/B tree whose code is the same as this change's: 2.0.4 (109ab0267) with the wrap, the order left
out and the legacy product's rule for factors never ±0, against 2.0.4 alone, on an RTX 3090. The title rendered at
1920x1088 to a 3840x2160 output with DLSS Performance (preset K), ray tracing on, no frame generation, the frame
rate capped at 60 (never reached), the same save on the autopilot route with the clock set to 13:00 at the start
and every 60 s and the same weather, the card's timer (`LEONIDA_CARD_TIMES=1`) on in both arms, each arm with its
own warmed shader cache, four counted runs of 480 s in the order A B B A. The median frame rate rose 0.37 fps
(+1.5 %: 25.55 against 25.18, each arm's two run medians averaged) and the graphics queue's card time a frame fell
0.57 ms (0.64 ms and 0.51 ms in the two pairs). Both runs with the rules were faster than both without, and no run
logged an error. Limits: one A B B A set. Compared stretch by stretch along the route, the arms still differ by
about 0.4 fps and 0.5 ms, but most of it comes from the first pair (the second pair: 0.08 fps and 0.27 ms), and two
runs of one build can differ by more than this frame rate gain, so take its size as approximate. The instructions
removed predicted 0.09 to 0.13 ms a frame; why the measured drop is larger was not measured (these builds record
no card time per program).
On an RTX 4070 Laptop (8 GB), the same tree against 2.0.4 at a 3840x2160 output with DLSS Performance (preset K),
ray tracing on, no frame generation, the same save on the autopilot route, four runs of 480 s in the order A B B A
with no compiles during them: the same frame rate (mean 13.15 fps in both arms, -0.2 and +0.2 in the two
pairs) and no error. That card's memory is 300 to 600 MB over its budget at that output, which can hide a gain in
the shaders' instructions.

## Bit 4: why a heap view needs no bound

1. **How heap views are read.** A translated program reads the title's views by SM 6.6 direct heap
   indexing: `createHandleFromHeap`, under a root signature flagged
   `D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED` (`crates/leonida-gpu/src/pipeline/host.rs`,
   `desc` of the root signature; the tests' `crates/leonida-shader/src/emit/host.rs` the same). No descriptor
   range is involved, so no range flag applies. The one table range there is, the lists' `t252`, is
   `DESCRIPTORS_VOLATILE | DATA_VOLATILE`, and bit 4 does not touch it.
2. **What D3D12 does past a view.** A descriptor heap view is bounds-checked: a read past it gives 0 and a
   write is dropped. Root descriptors have no bounds check (Microsoft's "Using descriptors directly in the
   root signature"), so the root views (`t252`, `t253`, `t255`, root SRVs and UAVs) keep their bound.
3. **How large a raw view can be.** D3D12 lets a buffer view have at most 2^27 elements
   (`D3D12_REQ_BUFFER_RESOURCE_TEXEL_COUNT_2_TO_EXP`), 512 MiB for a raw view. Our code enforces it:
   `buffer_view_ok` refuses a title's raw view of more, `HostHeap::raw_at` makes none of more, and the heap
   view stops at 512 MiB (`heap_view_bytes`), in `crates/leonida-gpu/src/descriptor/host.rs`. Tests
   `raw_views_past_the_most_elements_are_refused` and `the_heap_view_stops_at_what_a_raw_view_may_hold`.
4. **So the bound changes nothing.** Every raw heap view is smaller than `0x7fffffc0` bytes. For an offset at
   or past that, the bounded offset (`0x7fffffc0`) and the unbounded one both lie past the view: both read 0
   and write nothing. Below it, `UMin` gives the offset back.
5. **Why wider accesses keep it.** An access of several dwords at an offset within its width of 2^32 wraps
   inside itself on the hardware. The conformance test shows it: 2- and 4-dword raw stores at `0xFFFF_FFFC`
   write the view's first dwords on the card, and WARP removes the device. A single dword gave the same with
   and without the bound on every device tested. Bit 4 therefore drops the bound on a wider access only when
   the code bounds its offset by 2^32 less the access's bytes (`Module::u32_bound`), which excludes exactly
   those stores.

## Bit 1: an entry named as constants whose record is another view

1. **What the shader reads.** With bit 1, a table entry all lanes share that the layout names as a constant
   view, read at a fixed offset in its first 32 KiB, is read through a constant buffer view: the window its
   offset lies in when its dword says `CONSTANTS_IN_HEAP`, else the slot behind the entry's single slot, else
   the null one at `null_constants_slot` (`Lower::table_constants` in `crates/leonida-shader/src/emit/lower.rs`).
2. **What the host puts there.** For a constant view, the slot behind its single holds a constant buffer view
   of the same bytes as the raw view (`Constants::At` in `crates/leonida-gpu/src/draw.rs`), and the title's null
   constant view gets a null one (`State::null_constants`). The title's record may be another kind of view: a
   refused view, a view made at a single slot, or one from `view_entry` or `twin_entry`. For these,
   `State::single` makes the slot behind every single it hands out a null constant buffer view first (test
   `every_single_handed_out_has_a_null_constant_view_behind_it`). Singles go in pairs, and `SINGLES_AT_ONCE` is
   even (checked at compile time), so that slot is always one the list holds. Such an entry reads zeros at
   those rows, and so does a staged one (the null slot), where the raw path (bit 1 off) reads the view's
   bytes. For these entries the result is **not** the same as with bit 1 off. It is defined, though: never a
   descriptor another list left in the slot.
3. **Measured: none on the release route.** A diagnostics build of head 5d732ea4a (bit 1 on by default)
   counted these entries by the arm that gave their dword: named already, staged, refused, a single slot's
   view, `view_entry`, `twin_entry`, and bytes named by their place. The counts are totals, never reset. At
   every bind it also checked the dwords read as constants at fixed offsets whose record is no constant view.
   Both found 0 over about 10 minutes of the autopilot reference drive on an RTX 3090 (4K output, DLSS
   Performance, ray tracing on, 614 reports). Over the same run, tables' constant views were built or walked
   again 23,007 times a frame (median). The counting code is local to that measurement.
4. **Left for later.** `bytes_word` names a buffer view's bytes in the heap view (`BYTES_IN_HEAP`) without the
   `window_whole` check `table_constants` makes, and the shader's window index has no bound. Take an entry
   named as constants that gets such a dword:
   - a row in a window that is not whole reads zeros;
   - past 256 MiB + 32 KiB of the heap view, it would read whatever view lies in that slot.

   The count above found no such entry, and the heap view in that run held 5,567 whole windows (about 174 MiB).
   A host guard at `bytes_word`'s call site would close it: with bit 1, for an entry named as constants in a
   window that is not whole, no `BYTES_IN_HEAP`.

The switch defaults to `15`, bits `1`, `2`, `4` and `8`. Bit `1` became a default once measured with the picture identical
on four cards: bit `1` alone +4.2 % fps on an RTX 4070 Laptop at 4K, +4.4 % on an RTX 5070 Ti, -0.45 ms on an RTX
5090, neutral on an RTX 3090, a loss on none; the whole batch with bit `1` is +13 % on the RTX 4070 Laptop and +6.9 %
on the RTX 3090 against the previous default. Bit `8` became a default once measured on two cards ("Bit 8", point 6).
`LEONIDA_CONSTANTS_CBV=7` translates as the default before bit `8` did (one-dword raw loads, and no host bounds stated in
the code), `LEONIDA_CONSTANTS_CBV=6` as the default before bit `1` (no constant buffer views, and the host makes none),
`LEONIDA_CONSTANTS_CBV=0` as before all four rules. `LEONIDA_CONSTANTS_CBV_ONLY=<file>` limits the switch to the listed
programs, for measurements only.

## Bit 8: why one load reads what the one-dword loads read

1. **What is merged.** Raw loads of one 32-bit dword (component mask 1, alignment 4, no element offset) in
   one block, with no store, atomic, barrier or other call with an effect between them, through the same
   handle value, whose results nothing reads but their first component. Their byte offsets are sums of the
   same terms and of constants `c, c + 4, ...` modulo 2^32 (`add`, `sub` of a constant, an `or` with a
   constant below the lowest bit the other operand can have, an `and` that clears low bits of a sum whose
   constant has none of them). At most four make a group. Any such load is taken, the per-lane ones too; the
   ones found are mostly the scalar loads of several dwords through a table's buffer view (`lower.rs`
   `smem`), lowered one dword at a time. The pass runs in `Shader::finish` after the clean-up passes, also
   with `LEONIDA_SHADER_OPT=0` (only the dead-code pass after it is left out then).
2. **No offset wraps.** `Module::u32_bound` of the first dword's offset plus the group's bytes is at most
   2^32, so each dword's offset is the first one's plus its own bytes, exactly (a group whose last dword
   might pass 2^32 would read zeros where the one-dword load reads the view's start). The offset through a
   shifted view (`lower.rs` `shifted_in`: `UMax(off + shift, off)`, `off + shift` or `off` where the sum
   wraps) is read through to its sum for dwords of the same shift. `Module::u32_bound` of a sum is the sum
   of its operands' bounds, or 2^32 - 1 where that does not fit, which the check above refuses: so where
   the first dword's offset is such a sum, the sum does not wrap, and the other dwords' sums are it plus
   their bytes, below 2^32: none wraps, and each maximum is its sum. A dword at byte 0 is read at the shift
   itself (`shifted_in` gives the shift for the offset 0, and the clean-up folds `UMax(x, 0)` to `x` where
   an offset folds to 0): it is `0 + shift`, and joins the dwords of that shift. Where it is the first
   dword, the check bounds the shift itself, and the others' offsets are `4k + shift`, below 2^32 (so this
   is exact for any value read as `0 + v`). A maximum of any other shape, and a minimum, are not read
   through.
3. **On four bytes.** The first dword's offset has its low two bits known zero, as every dword then does.
4. **The host's bounds, stated.** A view's shift is a dword the program reads from the host (`t253`), and
   a list entry's offset in the heap view is made of a dword of the list (`t252`), so the code cannot bound
   them. The host writes only 0, 4, 8 or 12 as a shift (`raw_window`, `write_shift` its table's one
   writer, over a table made of zeros, which checks it in debug builds) and `SHIFT_STRUCTURE` (`0x80`), and
   names only bytes inside the heap view, at most 2^29 of them (`HostHeap::heap_view`, `heap_view_bytes`).
   With bit 8 the program keeps `shift & 0xfc` and `(entry & 0x03ff_ffff) << 4`: the same values for
   everything the host writes, and bounds the proof can use. Tests in `leonida-gpu` fail if the host could
   write a value the masks change. (A program run without the host's table bound reads an unset root view
   there, with or without bit 8.)
5. **Past a view's end.** Each dword of a wider raw load past a heap view's end reads zero as the one-dword
   load did, where the device bounds-checks per dword (the heap-bounds conformance test: RTX 4070, RTX 4060,
   WARP for raw loads in general). The GPU test runs both forms on the device and on WARP and compares them
   with the memory's dwords: through a view at a slot of its own whose raw view begins 0, 4, 8 or 12 bytes
   early (so groups lie 0, 4, 8 or 12 bytes past 16), with groups of two, three and four dwords that end
   before the view's end, cross it with any number of their dwords in, or begin at it, a group of four at
   byte 0 (read at the shift itself), and through the heap view. It passed on an RTX 3090 (driver 621.40)
   and on WARP.
6. **Measured, and why it is the default.** One counted A B B A run per card, one setting and one route each
   (the same save and drive in every run; each arm with its own warm translations and pipelines). RTX 3090
   (driver 621.40), the 2.0.4 tree with bit `8`, A = the switch unset (then `7`), B = `15`; 1920x1088 rendered to
   3840x2160, DLSS Performance preset K, ray tracing on, no frame generation, frame cap 60: 25.3 / 26.0 / 25.75 /
   24.95 fps, +0.75 fps (+3.0 %); graphics queue median 37.46 / 36.53 / 36.88 / 37.955 ms, -1.0 ms; p99 45.25 to
   44.1 ms; no errors, no device loss, card memory unchanged. RTX 5070 Ti (an earlier tree with the same pass,
   the batch at dc3474b5c): +1.1 % fps, graphics queue -0.37 ms. RTX 4070 Laptop (the same pass at b3cf5a495):
   +3.4 % fps in one A B pair. Those trees read a shifted view through a compare and select, not `UMax`:
   this code was not measured itself. Not measured: other settings and routes, AMD and Intel cards,
   Wine/VKD3D-Proton.
7. **The same rule on every host.** Nothing in it depends on the vendor: D3D gives 0 for each 32-bit component
   of a raw load out of bounds on its own (the `ld_raw` reference: "Out of bounds addressing on u#/t# of any
   given 32-bit component returns 0 for that component"), the one-dword loads' alignment 4 stays (`groups.rs`
   `make_groups` changes only the offset and the component mask: `args[2] = g.offset;`,
   `args[4] = self.i8((1 << g.words.len()) - 1);`), and the masks state what the host writes on every card.
   So bit `8` is on on every host, as bit `1` is: exact by the D3D rules, and run on an RTX 3090 and on WARP
   only. The whole book of one RTX 3090 run (19,059 programs, validated by `dxil.dll`), translated as an NVIDIA
   host with 32-lane waves, as an AMD RDNA 2 host with 64-lane waves and as a 32-lane host of another vendor,
   lost no translation at `15` against `7` on any of them, made none newly invalid and unlinked no pipeline.
   `LEONIDA_CONSTANTS_CBV=7` is the way back.

**What bit 8 changes, for an A/B.** The two masks change the DXIL of nearly every program that reads a
table's view, whether or not a load merges, and they give `CBV_UNGUARDED` (bit 2) and `CBV_HEAP_UNGUARDED`
(bit 4) bounds to use: accesses through shifted views at fixed offsets lose their `UMin` where those rules
allow. An A/B of bit 8 measures the merges, the masks and the bounds left out together. Each arm needs its
own warm translations and pipelines, with the switch set to the same string in its warm and measured runs.
With bits 2 and 4 off, offsets keep their `UMin` (a call per load, which the pass cannot see through) and
almost nothing merges: bit 8 alone adds little but the masks.

## 16-bit pairs kept packed (`LEONIDA_HALF_PAIRS`)

The console exports a vertex or mesh program's 16-bit attributes two per dword of a parameter. The translation
declared each 16-bit value a 32-bit component of its own: the export widened each half, the pixel narrowed it back.
With the switch on such a parameter travels as the console packs it, one u32 component per dword: a mesh group's 16-bit
outputs take half the output storage, which is taken per component. It is on by default on every NVIDIA card where the
game does not run under Wine or Proton (measured faster on an RTX 3090 and an RTX 5070 Ti, both under Windows), and off
on AMD and Intel cards and under Wine or Proton (vkd3d-proton gives the barycentrics and the vertices' values through
its own path) until it is measured there (`hpairs::NVIDIA_DEFAULT_ON`, put in force by the maintainers' decision
although the rare translator events below, which came at on and once without half-pairs code, are not explained). `0`
turns it off and `1` on on any host (or the words listed in `docs/environment-variables.md`); the start line says the
level and why. Holding the default off again changes its tests (`on_by_default_on_an_nvidia_card_outside_wine_as_set`,
`leonida`'s `the_half_pairs_level_keys_the_fingerprint_on_this_host`) and these docs.

**Rare translator events (seen at both levels).** Whole-book runs (`tests/half_pairs_book.rs`, below) and one repro
process have met two kinds of rare event that do not come back when the same programs are translated again:
- access violations and panics, so far all at on: an access violation and a panic ("forward reference outside a
  phi", in the bitcode writer) with the DXIL validator loaded in the process; without it a panic (an index out of
  range in `structure.rs` `meet_in`, which safe code cannot reach unless memory changed under it) and the access
  violation of the first control below; and one more access violation, at on without the validator, in a repro
  process that translated one program alone and then among its neighbours;
- a translation that never ended, once, in main's translator, which has no half-pairs code (second control below).

Two controls, 25 runs each, without the validator, the host taken as NVIDIA's, 4 threads, run side by side:

| Control | Pass position | Level | Passes | Events |
|---|---|---|---|---|
| This branch, passes as set (off then), on, off, unpacked | 1 | off | 25 | 0 |
| | 2 | on | 25 | 1: an access violation in a hash map lookup in `emit::bitcode` |
| | 3 | off | 24 | 0 |
| | 4 | off (producers unpacked) | 24 | 0 |
| Main's translator (2.0.4, before this switch), three passes | 1 | off | 25 | 0 |
| | 2 | off | 25 | 1: a translation that never ended, looping in `bitcode::opt::map_operands` under `Module::merge` (`Module::optimise`) |
| | 3 | off | 24 | 0 |

Over every whole-book pass of this branch through 2026-12-15 (producers-unpacked passes left out), the access violations
and panics came 4 in 100 passes at on and 0 in 114 off (one-sided Fisher p about 0.046); after each process's first
pass, 4 in 71 at on and 0 in 68 off (p about 0.07); without the validator, 2 in 82 at on and 0 in 96 off (p about 0.2).
The hang is an event of the other kind: 1 in 169 off passes with main's 74 counted. Two things confound the level: the
validator (two of the four came with it loaded) and the pass position, or how long the process had translated (none came
in a first pass of this branch's or main's book processes, 0 of 100). An
access violation (exit code only, no fault report; where it happened is not recorded) was also seen once in a book
run of another local tree without half-pairs code (other unpublished translator changes, the validator loaded, in a
first pass, after about 1.5 minutes). The two programs at the first control's access violation and at the
`meet_in` panic translate to the same code on and off. The program of the `meet_in` panic, translated at on 200 times
alone and 200 rounds among its 64 neighbours each side on 4 threads (25,800 translations more), gave the same code
every time, the book's. Whether packing changes the rate is not known: one event against one in the matched second
passes cannot show it. The default is nonetheless on with NVIDIA cards outside Wine or Proton, by the maintainers'
decision; `0` turns it off. The events are reported in the pull request that adds this; the repro tests are below.

On a second machine, as the maintainer's agent reported them (OreoFR's RTX 4070 Laptop, with its own capture of the
book: 16,397 programs): main's translator at 109ab0267, without half-pairs code, met no event in 300 book passes (150
without the validator, 150 with it); this branch at cdaa1c72d with `LEONIDA_HALF_PAIRS=1`, the host taken as NVIDIA's
and `dxil.dll` loaded (2 processes of 4 threads) met no access violation, panic or hang in 46 runs, 138 passes (the run
stopped at 46 of the 50 planned, at OreoFR's request). At the RTX 3090's rate after a first pass (4 in 71 through
2026-12-15), about 5 were expected over its 92 passes after a first pass, about 8 over all 138; the report, from the
rate then (4 in 59) taken as exact, put the chance of none at about 0.1 %. Between the two machines, at on after a first
pass (4 in 71 against 0 in 92), a one-sided Fisher test gives p about 0.034.

How the controls were run. The first is the book test with `LEONIDA_HALF_PAIRS=0`, `LEONIDA_TEST_NVIDIA=1` and
`LEONIDA_TEST_ON_FIRST=1` (its as-set pass is then off). The second ran a copy of the pass loop and fault report of
`each_pass_over_the_book_translates_alike` built against main at 109ab0267 (main has no `hpairs`), with
`LEONIDA_TEST_BOOK`, `LEONIDA_TEST_OUT`, `LEONIDA_TEST_JOBS=4`, `LEONIDA_TEST_NVIDIA=1` and three passes; this
branch's analogue is that test with `LEONIDA_HALF_PAIRS=0`: the same output, not the same code. The repro is
`one_program_translates_alike_alone_and_among_its_neighbours`. Both locations in the table were found by hand: the
access violation from the test's report (module and offset) and the build's symbols, the hang from stack samples
of the stuck thread. The pass loop has no watchdog: a translation that never ends is not reported, the run only does
not end.

**Measured** on earlier builds of this change, then off by default, and not re-measured on this head (main's
own changes since then alter most translations in both arms): counted A B B A, the switch unset (A) and `=1` (B), each
arm its own warm cache, 0 errors and 0 pipeline failures, the same refusals in both arms. A 1080p render to a 3840x2160
output (DLSS Performance, preset K), ray tracing on, no frame generation; on the RTX 3090 the card timer
(`LEONIDA_CARD_TIMES=1`) was on in both arms. The builds: on the RTX 3090 (NVIDIA driver 621.40) an executable built
from a local merge of an unpublished earlier version of this branch into a local tree (no public commit); that
version's `hpairs.rs` and `lower.rs` differ from 2cf2e8d36's (whether their translations differ was not checked). On
the RTX 5070 Ti main at fd2cdae4e with 2cf2e8d36 merged; its driver version is not known to us. Each figure is the mean
of the arm's two runs: fps; the frame time is each run's median frame time, present to present (so not 1000 / fps);
the graphics queue's time a frame (on the RTX 3090 as a range); the heaviest mesh and pixel family's card time a
frame.

| Card | fps, off to on | Median frame time | Graphics queue | Heaviest mesh and pixel family, a frame |
|---|---|---|---|---|
| RTX 3090 | 25.2 to 26.6 (+5.6 %) | -2.25 ms | -1.9 to -2.45 ms | 0.97 to 0.67 ms |
| RTX 5070 Ti | 35.58 to 36.85 (+3.6 %) | -1.05 ms | -1.13 ms | 1.65 and 1.88 to 0.89 and 0.89 ms (each run) |

**What the values rest on.** A dword read flat is the producer's bits, stored and loaded as they are. An interpolated
16-bit value is computed by the pixel from the three vertices' dwords (`attributeAtVertex`) and the driver's
barycentrics (`SV_Barycentrics` of the read's own mode), where off the driver interpolated it. Widening and rounding are
the ones off, so the value is within one f16 ulp of the host's own interpolation (the tests' bound, and two ulps for its
quad differences, from which a sample's level of detail comes). On an RTX 3090, and on WARP with the triangle face on,
every value tested is the one off. WARP's barycentrics are wrong at a slant (vertices of different w): there the values
are wrong with the switch on and right off. AMD and Intel cards are not tested (wave64 or otherwise), nor is Wine or Proton
on any card, which is why the measured default leaves the switch off there.

**Limits.**
- Lines and points: a value interpolated on a line or a point would read `attributeAtVertex(2)` (and 1 on a point),
  which D3D12 does not define there. A pipeline whose topology type is line or point (D3D12 types 2 and 1, strips
  included) and whose first stage packs therefore runs both stages unpacked (`pipeline/host.rs` `forms_for`,
  `hpairs::Primitive`), off's picture (GPU test on a line and a point list). Mesh programs draw triangles only: the
  translator refuses any other (`lower.rs` `mesh_prologue`, "a mesh shader not drawing triangles"). The book has no
  line or point pipeline (the book test counts them).
- Wine and Proton are told apart from Windows by ntdll's `wine_get_version`: a Wine setup that hides it reads as
  Windows and takes the NVIDIA default (on).
- MSAA: DXIL takes one perspective and one noperspective barycentrics element, so with the switch on a second mode of
  the same kind (centroid, sample) reads the first one's element. That is the same at one sample a pixel, not under
  MSAA, where a sample read folded into a center element no longer makes the program run per sample. Off, the
  barycentrics are chosen as before the switch (a second mode of one kind takes an element of its own, which DXIL
  refuses), pinned by their modes and the refusal (`off_the_barycentrics_are_chosen_as_before`).
- A vertex difference (P10, P20) or a flat read of a packed dword's high half fails the program's translation.
- A producer that declares an element in a packed parameter's rows that its pixel does not declare packs nothing
  where the pixel packs: their pipeline does not link.
- A pixel that declares an element in a parameter's rows that its producer does not (a barycentrics element there, for
  one) packs nothing where the producer packs: their pipeline does not link either.
- Where the pairs replace a pixel's signature (a parameter packs, or an unread 16-bit input is left out), its 16-bit
  inputs are laid out from the console's signature (`Lower::layout_inputs`). A 16-bit value behind a console
  barycentrics element that the program read first, which off lays out as its row's lead, then fails the program's
  translation with the switch on (no pipeline is made). None of the book's programs fails to translate on.
- A pixel program replaced by hand-written code (`shader_replace`) declares the pairs unpacked. Its pipeline's first
  stage then runs its program's translation unpacked (`translate_unpacked`, a cache entry of its own) where that
  translation packs, so the two link and draw as off. A translated pixel beside a replaced vertex or mesh program runs
  unpacked the same way (its quad mask variant too), whether or not that program's translation packs: a translation more
  where the pixel packs nothing. No such replacement ships.
- Rectangle lists: the geometry stage that makes a rectangle's fourth corner (`rect_list_gs`) continues float outputs
  and copies the first vertex's integer ones, so a packed dword would carry the first vertex's two values into the
  rectangle's second triangle. A rectangle-list pipeline whose first stage packs therefore runs both stages unpacked
  (the pixel's quad mask variant too: `translate_quad_masked_unpacked`), which is off's picture
  (`pipeline/host.rs` `stage_forms`). None of the book's 411 rectangle-list pipelines of a vertex and a pixel program
  has a vertex program that packs.
- Cost: about 9 DXIL instructions per interpolated value read; producers lose 24 to 32 each on average.

**The title's book** (`tests/half_pairs_book.rs`, every vertex, mesh and pixel program of the pipelines a run kept;
its compute programs are not translated there): 16,377 programs, none fails to translate either way, and all 85,149
pipelines of a producer and a pixel link either way (the signatures' link; the translations are not validated
there). 6,997 programs translate otherwise packed (189 vertex, 3,166 mesh and 3,642 pixel programs), held by 11,124
of the book's 94,123 pipelines. Off (`0`, or unset with the host taken as not NVIDIA's), the translations are
byte-identical to the parent dcbd3c911's, all 16,377, forced off with the host taken as NVIDIA's and not; unset with the
host taken as NVIDIA's (the default on there), and with `1`, they are those on. Each of the 7,851 vertex and mesh
programs translates unpacked (`translate_unpacked`) to its translation off (3,355 of them pack on). It has no line or
point pipeline. Of its 414 rectangle-list pipelines, 411 have a vertex and a pixel program, and in none of them does the
vertex program pack.

**The first start after the update** translates every program again, as after any change of the translator.
Pipelines are named by their code. Off (the default on AMD and Intel cards and under Wine or Proton, and with `0`) the
book's programs translate to the code before the switch, so none of their pipelines is made again (vertex, mesh and
pixel programs; compute programs, which the book does not translate, by reading the code: the switch's paths are those
of vertex, mesh and pixel programs). On (the default on an NVIDIA card outside Wine or Proton, and with `1`), those
holding a program that translates otherwise packed (11,124 of the book's 94,123 entries; quad mask variants made from
them are not counted) are made again, and the others keep their names and the driver's blobs. These follow from the
book's byte identity and the pipelines' names; no first start was run on a device to count them.

**To bisect** a visual difference seen with the switch on (`LEONIDA_HALF_PAIRS=1`, or unset on an NVIDIA card outside
Wine or Proton), run with `0`: every program of the book translates as before the switch. The translations of the two
levels are kept apart, so the first start after a change of level translates every program again and makes the pipelines
whose code changed again. A difference that goes away with `0` comes from the packing: report it with the pixel
program's hash and its producer's.

## Translator contract: host-specific forms

The translator lowers each console program for the host GPU it runs on. Most of what it
does is the same on every host; the rules below are forms that depend on the host's
vendor, and each says how it was confirmed. A form for one vendor must leave the DXIL of
every other host byte for byte as it was: that is what its test checks first.

The host's vendor and generation reach the translator from the host device
(`crates/leonida-gpu/src/host.rs`, before any program is translated) and, offline, from
`LEONIDA_HOST_AMD` / `LEONIDA_HOST_RDNA2` / `LEONIDA_HOST_RDNA3` (`leonida translate`).

What is wrong on the driver of one NVIDIA generation alone is switched off there by itself
(`crates/leonida-gpu/src/by_generation.rs`): the switch's variable is set as soon as the card is
known, so that generation has the key and the translations of the switch set by hand, and no source
of the translator knows of it: no other card's key changes.

The translation cache's key hashes the translator's sources (`leonida_shader::sources`,
`crates/leonida-gpu/src/shader_cache.rs`), so any line added for AMD would change the key of
every NVIDIA player and make them translate and precompile everything again. The AMD code in
the translator's core sources therefore sits between `// amd-only: begin` and
`// amd-only: end` lines, and a line it replaces is kept as a `// amd-key: <line>` comment.
On a host where no AMD form is on, `sources()` gives each file without those parts, with its
`// amd-key:` lines as the lines they name, and without the files made for AMD hosts alone
(`emit/amd.rs`, `emit/bitcode/opt/shared_values.rs` and its check; `emit::amd::key_sources`): the text from before the AMD forms, so the same key. On an AMD
host (or with a form switched on anywhere) it gives the files as they are and a last entry
naming the host and each form. A part marked so must only add code that does nothing with
every form off; anything else goes outside the marks, where it changes the key as before.
`crates/leonida-gpu/tests/translation_key_base.rs` compares the key's sources with those of
a git ref (`LEONIDA_KEY_BASE=<ref>`, SKIP without it).

A part between `// option-only: begin` and `// option-only: end` is left out of the key on every
host, AMD ones too: code for an option of the player's that does nothing as the option comes, and
gives the programs it changes a key of their own (`emit/postfx.rs`, whose text that key takes in).

### AMD hosts (`crates/leonida-shader/src/emit/amd.rs`)

Each form is on by default on an AMD card (`VendorId == 0x1002`) and off on every other;
its switch says `0` or `1` on any card. None has run on an AMD card in this project yet:
each was found needed by other ports of the title on Radeon cards, and is confirmed here
only by tests that build the DXIL on both hosts or check the form's condition.

| Rule | Switch | What changes on an AMD host | Why | Confirmed by |
|---|---|---|---|---|
| Coherent views | `LEONIDA_COHERENT_VIEWS` | In a compute program with a group barrier, a view read and a view write or atomic, every heap UAV is annotated globally coherent (resource property bit 14). | The console runs a thread group on one compute unit; an RDNA host may run it on a work-group processor of two compute units with a vector cache each, so a write before the barrier may not be seen after it by a wave on the other unit. | `coherent_views_on_an_amd_host_only_for_programs_that_meet` (lower.rs): same DXIL on both hosts without the barrier, different with it. |
| First-lane view index | `LEONIDA_HEAP_FIRST_LANE` | In a pixel program, a view index alike in every lane (handle not marked non-uniform) but not a constant is read with `WaveReadLaneFirst` before its clamp and handle. | AMD's Windows compiler (RDNA 2 to 4) was seen to make an address outside the view heap of such an index and remove the device. Every lane holds the same value (scalar registers on the console), so the read changes no result. | `only_a_pixel_programs_uniform_variable_index_is_read_from_the_first_lane` (shader.rs). |
| Structure builder fences | `LEONIDA_BVH_FENCES` | A device memory fence (`dx.op.barrier` mode 2, UAV global fence, no group wait) before each buffer or global atomic of a compute program reading a spilled user-data table (the console's ray tracing structure builder). | Another thread group was seen to read a node before its writes landed. | `only_the_structure_builders_atomics_get_a_fence_and_only_with_the_form` (lower.rs). |
| 32-lane retry | `LEONIDA_WAVE32_RETRY` | A compute program refused for the host's 64-lane waves is translated again, IR included, with the 32-lane forms (those NVIDIA runs), declaring `WaveSize(32)` where its lanes matter. Compute only: the wave size of other stages is the driver's. | RDNA runs waves of 32 and 64; the 32-lane forms are the tested ones. A program that translates the first time is unchanged. | `a_refused_program_is_tried_for_32_lanes_only_on_a_64_lane_host_with_the_form` (mod.rs). |
| No live quads | `LEONIDA_NO_LIVE_QUADS` (Intel cards under Windows too) | A pixel program's killed lanes do not go on with their quad by asking it (`isHelperLane`, quad reads at the kill): they leave at the kill, or every lane goes on (next rule). | With the asking form AMD's Windows driver removed the device seconds into the world, and Intel's compiler read a null pointer making the pipelines on an Arc B580, which ends the game. | Translation tests of both kill forms exist already (`structure::without_live_quads`); the switch only picks between them. |
| Kills go on | `LEONIDA_KILLS_GO_ON` (off by default on RX 6000 cards too) | Under the rule above, a program whose kills sit where a quad's lanes are together has every lane go on past them, the killed ones until the export, which discards them; one that does not translate so leaves at the kill. | Leaving at the kill, the lanes beside a killed one lose their quad partners: undefined derivatives past it (thin stepped outlines above tree tops). Not run on RDNA 2 by the ports that had it. | `Lower::quad_live` answers true everywhere under it, as it does already at kills inside per-lane branches. |
| Split joins | `LEONIDA_SPLIT_JOINS` (under Windows only) | In a compute program whose thread group is one console wave, a descriptor joined where lanes that took a branch of their own meet again is each lane's own, a non-uniform handle, from the start; the retry that has the whole wave take the branch is not asked for it. | AMD's compiler crashed on the form the retry makes, and RX 7000 and RX 9000 cards lost the device on the way into the world, two other ports found. A lane that passed the branch by keeps the descriptor it had, where the console's SGPRs hold the wave's one: every NVIDIA card has this form for the console's 64-lane programs. | `a_join_after_a_per_lane_skip_is_each_lanes_own_on_an_amd_host` (buffer_tests.rs), with the DXIL validator where it is installed. Over the title's 25,889 shader containers it changes 656 compute programs (602 of them the ray traced hits' materials), all of them valid; in each one the two forms name the same descriptor in every lane: every way to the join loads it from one place, or the lanes that meet there all came the same way, by a branch on a value the wave shares. Not run on an AMD card here. |
| Heap indices apart | `LEONIDA_HEAP_INDICES_APART` | The clean-up passes do not make one value of two equal heap indices where one is of a handle marked non-uniform and the other of one that is not. Equal indices of one kind are still one value. | A buffer's size query has its own non-uniform handle (below). With the two handles' indices merged, `amdxc64.dll` faults all the same (read of address 8 at `+0x861b9f`): 22 compute programs on an RX 9070 XT, none with the indices apart. | `heap_indices_of_two_kinds_stay_two_values_on_an_amd_host_only` (opt.rs). |
| Helper handles | `LEONIDA_HELPER_HANDLES` | In a pixel program, a view whose descriptor address comes, through scalar instructions and joins, from a first-lane read that helper lanes have their own value of takes a non-uniform handle, and its index is not read from the first lane. | Its index may differ between the lanes of a host wave, and the handle said otherwise: device lost on an RX 9070 XT. | `a_view_at_an_address_helper_lanes_have_their_own_of_is_non_uniform_on_an_amd_host` (lower.rs). |
| Dword compares | `LEONIDA_DWORD_COMPARES` | `v_cmp_*_u64`, `v_cmp_*_i64` and the carry of `v_mad_u64_u32` compare the high dwords, then the low ones, instead of one 64-bit compare. | AMD's compiler orders 64-bit integers as if their dwords were swapped where the two sides share a dword (124 of 324 cases wrong on an RX 7900 XT; an RX 9070 too). | `dword_compares_of_64_bit_integers_are_exact` (buffer_tests.rs): every compare and the carry over 686 cases with shared dwords, both forms, on the PC's card and on WARP. |
| Join edges | `LEONIDA_JOIN_EDGES` | Blocks with no instruction that only branch on are left out of the module. | A loop whose exits all lead to one join has one exit, as DXC writes it. With one empty block per exit AMD's compiler kept more values live: 144 vector registers against 72 and 96 against 45 in two compute programs on an RX 7900 XT. No instruction moves. | `empty_edges_into_a_join_are_left_out` (bitcode.rs), and the crate's tests with the form on. |
| Loop exit | `LEONIDA_LOOP_EXIT` | A loop whose last block only jumps back meets its iteration limit in the branch before that block and leaves through the loop's own exit, not by returning from the program in the latch. | That return inside every loop made AMD's compiler keep the whole program's values live through its loops: 256 vector registers and spills in a ray tracing gather on an RX 7900 XT, 144 without. Only a lane stopped by the limit goes another way: on after the loop. | `a_latch_behind_a_branch_is_counted_by_the_branch_on_an_amd_host` (buffer_tests.rs), on the PC's card and WARP; the crate's tests with the form on. |
| Joined index | `LEONIDA_JOINED_INDEX` (RX 6000 cards only) | In one compute program (`3e28ebd6128bd351`), every view handle with a variable index is marked non-uniform. | It picks views behind a per-lane branch; RDNA 2's compiler gave every lane one lane's view. | `only_one_programs_variable_indices_are_marked_and_on_rx_6000_cards_only` (amd.rs). |
| Heap kinds | `LEONIDA_HEAP_KINDS` | A read of a buffer picked from the view heap by a computed index runs only where the host's table of strides says the slot holds that kind of view, and gives zero elsewhere: raw loads where it has a buffer's stride, constant loads where it has the mark `SLOT_STRIDE_CBV`, which the host writes for constant buffer views on such a host (`descriptor/host.rs` `stride_word`). Stores, atomics and typed views keep their paths. | A slot of a texture, or an empty one, was read as a constant buffer, and raw loads ran whatever the slot held; a Radeon can fault on an image's descriptor read as a buffer's. | `heap_load_kind_guards_raw_and_constant_reads_on_radeon`, `explicit_format_buffer_loads_use_the_raw_heap_guard` (lower.rs), `stride_word_distinguishes_amd_constants_from_null_without_losing_flags` (descriptor/host.rs). |
| Own floats | `LEONIDA_OWN_FLOATS` | `v_max_f32` and `v_min_f32` are DXIL's `FMax` and `FMin` without the operations that put -0 below +0, and a conversion to 16 bits rounded toward zero is `LegacyF32ToF16`. | An AMD card has the console's instructions: they order the zeros and round so themselves. Fewer operations in nearly every program. If a driver did otherwise, the sign of a zero or the last bit of a 16-bit value would differ. | `the_hosts_own_max_min_and_narrowing_give_the_same_numbers` (buffer_tests.rs), on the PC's card and WARP; the order of the zeros itself is only known on AMD cards from another port. |
| Shared values | `LEONIDA_PLACE_VALUES` | In a compute program, each instruction whose value does not depend on where it runs and that cannot trap goes up to the block of its last operand, where equal ones become one, then down to the lowest block above its readers, never into a loop nor below a call that may read it in another lane (`bitcode/opt/shared_values.rs`). Put back unless at least 3000 instructions and a fifth of the program become one with another, and unless no more registers are live at once by the estimate (`CS_ScreenProbes_ActivateRays`, `39f0e9aeb156a61c`, is kept whatever that says). | That program repeats a search tree's arithmetic on each way through it: more registers than there are, the rest in memory. Measured elsewhere, not by us: 133 ms a frame before and 1.6 after on an RX 6600 XT, 0.72 and under 0.12 on an RX 7900 GRE. | The tests of `shared_values/tests.rs` (400 random programs of four lanes among them); `leonida translate --list` compares each program kept with what it was, value by value (`shared_values/check.rs`). |
| Local lane masks | `LEONIDA_LOCAL_LANE_MASKS` | On RX 6000 cards, in the irradiance cache's ShadeVerify and Shade (`a53a7977fe762268`, `5a51983c7d66607b`) and in what the form above places (but `39f0e9aeb156a61c`), and/or/xor of lane conditions is not shared between blocks, only inside one. | Shared, too many probes were refused there and the shading took longer at night, by another port's report. | `local_mask_placement_prevents_both_motion_and_reuse_across_blocks`, `lane_masks_stay_local_in_two_programs_alone`. |
| Helper at entry | `LEONIDA_HELPER_AT_ENTRY` | On RX 7000 cards under Windows, five pixel programs whose lanes go on past the kill ask `IsHelperLane` once at the entry, not in each round of the loops that take lanes apart. | The driver hung in them, by another port's report. Their kills are at the export, so no lane becomes a helper in between. | The five programs translated and validated offline (28, 6 and 4 questions become one in three of them, the two others asked none); not tried here on such a card. |
| Repeated test | `LEONIDA_REPEATED_TEST` | In one compute program (`dd24ff46af3ae6ee`, people's skinning with velocity), the second branch on "the list is empty", on the side where a search of that list found a record, goes its one possible way. | Decided by then, so no result changes; RDNA 3's compiler could take the wrong side and the skinned geometry went wrong. | `a_test_repeated_after_a_search_goes_one_way_in_its_program_on_an_amd_host_only` (opt.rs). |

The forms of an Intel card under Windows (`VendorId == 0x8086`; under Wine another compiler
takes the programs): "no live quads" above, its lanes leaving at the kill, and these, off on
every other card. Another port found each needed on an Arc B580; none has run on one here.

| Rule | Switch | What changes on an Intel host | Why | Confirmed by |
|---|---|---|---|---|
| Group memory fences | `LEONIDA_LDS_WAVE_FENCE` | In a compute program whose console wave runs as one host wave, a fence of the thread group's memory (`dx.op.barrier` mode 8, no wait for the threads) before each `ds_*` access to it. | The console runs a wave's lanes in step: a lane reads what another stored one instruction before. DXIL promises no such order, and Intel's compiler moves the read ahead: 8 x 8 squares of shadow lit or dark at random. | `a_wave_of_an_intel_card_fences_each_access_to_the_groups_memory` (buffer_tests.rs). |
| Bytes apart | `LEONIDA_BYTES_APART` | A `v_perm_b32` by a constant selector whose bytes move by more than one distance takes each as a field of eight bits (`Ubfe`), then puts them in place. | Intel's compiler knows a byte swap in the shifts and masks of the shorter form and made a wrong one, the low byte twice. | `bytes_put_together_apart_give_the_same_dword` (buffer_tests.rs), run on the PC's cards and WARP. |
| Table atomics | `LEONIDA_TABLE_ATOMICS` | In one compute program (`214cae4f6e1ef745`, the exposure's histograms), the two atomics are of a typed view of 32-bit unsigned integers, at the element. | The title's views are typed; a raw atomic through one is not defined, and an Arc B580 lost the bins from the 64th on. | `the_histograms_add_through_their_typed_views_on_an_intel_card` (buffer_tests.rs). |

Already the rule on every host and kept: a buffer's size query takes a non-uniform handle
of its own (an `amdxc64` crash otherwise; `Lower::size_view_handle`). Integer bit fields,
24-bit multiply-adds and high products have always been lowered as plain shifts, masks and
multiplies here (other ports had `dx.op` forms of them that crashed `amdxc64`).

Known open question for AMD hosts: a pixel program has no `WaveSize`; the translator
lowers its cross-lane code for 64 lanes on a 64-lane host, while the driver picks the
pixel stage's wave size. To be checked on a Radeon card first.

### Options the player sets

A translator rule an option turns on must leave every translation byte for byte as it was
with the option off, and the shader cache's key of every program as it was: the key of a
program the rule changes takes the option only when it is on and the program changes.

| Rule | Option | What changes with it on | Why | Confirmed by |
|---|---|---|---|---|
| Composite vignette | `no_vignette` (`F1` Quality, Effects; `LEONIDA_NO_VIGNETTE`), read at the start (`crates/leonida-shader/src/emit/vignette.rs`) | In a pixel program with `s_buffer_load_dwordx4 s[n:n+3]` at byte 0x220, `s_waitcnt`, `s_cmp_eq_u32 s[n+3], 0`, `s_cbranch_scc1 +83`, that branch becomes `s_branch +83` before translation (one word; none in a program with a code rule of its own). Its cache key is the rules digest hashed again with a tag (`vignette::keyed`). The two of those programs that have a hand-written one in their place, `6318f669e4f17d65` and `7c649c422f6208e4`, run as that translation while the option is on (`crates/leonida-gpu/src/shader_replace.rs`, `left_to_translation`): the hand-written ones draw the vignette. | The final composites draw the permanent vignette in that block behind a test of its weight; the branch is the one the title takes with a weight of 0. | The shape, from another port's corpus count (credits); here hand-written programs of that shape and of near ones (`vignette.rs` tests: the one word changed, nothing else, nothing with the switch off) and hand-written containers (`crates/leonida-shader/tests/vignette_option.rs`: with the switch on, the others translate byte for byte as with it off and keep their keys; the composite's shape alone gets another key). The count over the game's own `shaders.rpf` (26 503 records, 25 889 programs) is `apps/leonida/src/shader.rs`, `the_permanent_vignette_is_in_the_final_programs_of_the_game` (ignored, `LEONIDA_GAME_DIR`): 13 programs, the twelve final composites and the late one, none with a code rule of its own, each of which translates to other code; the two replaced ones are the two set aside. Up to 2.1.4 and in the 2.2.0 test builds they were not, and the option changed a translation the default folder never ran: a player's log of 24 December 2026 has both "shader replaced". Each final program drawn is now said at its first draw (`crates/leonida-gpu/src/pipeline/vignette.rs`). Not yet compared in the game. |
| Depth of field, heat haze | `depth_of_field`, `heat_haze` (`F1` Quality, Effects; `LEONIDA_DEPTH_OF_FIELD`, `LEONIDA_HEAT_HAZE`; both on), read at the start (`crates/leonida-shader/src/emit/postfx.rs`) | With depth of field off, in a pixel or compute program every clamp of a circle of confusion, `v_med3_f32 coc, x, low, 23.0` with `low` -23.0 or 0, becomes `v_mov_b32 coc, 0` and two `s_nop`. With the heat haze off, the early composites' `s_cbranch_vccnz` over the distortion (after the constants at byte 0x118) becomes `s_branch`, and the in-scattering programs' guard takes the "no haze" side for every lane. Same lengths; none in a program with a code rule of its own. The cache key of a program they change is the rules digest hashed again with a tag, this file and which of the two (`postfx::keyed`). | The console's own ways of a pixel in focus and of a frame without haze. | Hand-written programs of the shapes and of near ones (`postfx.rs` tests, from the port they come from); the count over the game's own `shaders.rpf` is `apps/leonida/src/shader.rs`, `the_screen_effects_are_a_few_programs_of_the_game` (ignored, `LEONIDA_GAME_DIR`): 12 programs for depth of field (four of them the console's own temporal resolves), 6 for the heat haze, each of which translates to other code. Two of them have a replacement shader, which is left aside while its effect is (`shader_replace.rs`, `left_to_translation`). Not yet seen in the game. |
| Reflections' upscale: skipped texels, bounded denominator | `LEONIDA_REFLECT_SKIPPED_TEXELS`, `LEONIDA_REFLECT_UPSCALE_DENOM` (both off; for a measure), read at the start (`crates/leonida-shader/src/emit/reflect.rs`) | In a compute program that tests bit 29 of a flag after `v_cmpx_ne_u32 -1` (the bilinear path) and has the hashed fallback (`v_mad_u32_u24` by 0xc083c5 within 48 instructions, `image_load` of one channel into v<f>, `s_waitcnt`, `v_cmpx_ne_u32 -1, v<f>`, `s_cbranch_execz` over scalar loads, waits and at least one `s_nop` to an `image_load` of three channels at the same address), and whose v<f> is written before any read from the fallback's join on: the test becomes `v_lshlrev_b32 v<f>, 2, v<f>` ; `v_cmpx_le_i32 0, v<f>` and the branch one word shorter, in the room of one `s_nop`. With the second switch, in the same program, `v_fma_f32 d, -luma, k, 1.0` ; `v_rcp_f32 _, d` (after `v_fmac_f32` of Rec. 709's blue weight) gains `v_max_f32 d, 1e-3, d`, in the room of the `s_waitcnt` on each side. Same lengths, no branch may land inside a changed stretch, none in a program with a code rule of its own. Its cache key is the rules digest hashed again with a tag and which of the two changes (`reflect::keyed`). | Hypothesis from reading the disassembly, not yet measured: the fallback reads the colour of a texel the ray budget left out (bit 29, flag copied by the budget's fill), stale this frame: isolated bright points in DLSS's input, twice as many at GI medium as at high. The bilinear path refuses that texel; with the switch the fallback refuses it too (colour 0). | Hand-written programs of the shape and of near ones (`reflect.rs` tests: words decoded back, branch target kept, code after the stretch unchanged, nothing for other shapes, stages, a branch into the stretch, a flag read after the join, nothing with the switches off). Count over this project's corpus of 26 503 programs (`tests/reflect_corpus.rs`, ignored, `LEONIDA_CORPUS_DIR`): the fallback's shape in 4 programs, the four builds of the denoiser's opaque upscale (with and without frame statistics, full and standard), the denominator in the 2 full ones; no other program. Not yet seen in the game. |

The permanent vignette's rule is what is left where the `no_vignette` option cannot act at the source: on game build
1.0.2.1 the values the title makes its post-processing settings from are given what does nothing while it does
(`apps/leonida/src/dark_edges.rs`, `leonida_game::hooks::PictureValues`: the intensity 0, the screen gradient's 30 colours
and factors 1; the vignettes the title is asked for, by its missions and scripts, not on), all of it as it was once
that is done, and no program changes. The place is checked before the hook is set: the call, the index and the default of
the 31 variables, and the names of five by their hashes. Tests: the values changed, put back, and left alone where the title
wrote meanwhile; the refusal for each place that differs. Not yet seen in the game.

## Layer passes before the upscaler

Passes of the layer's own on the colour the title hands its upscaler. They change no translation and no shader's
key; off, nothing is made or recorded.

| Pass | Switch (default) | Where | What changes with it on | Confirmed by |
|---|---|---|---|---|
| Spikes bounded by the pixel's reprojected history | `LEONIDA_UPSCALER_SPIKE_CLAMP` (off) | `crates/leonida-gpu/src/firefly/temporal.rs` (`record`, `SHADER`), called from `crates/leonida-gpu/src/dlss.rs` (`dispatch`) | DLSS gets a texture of ours in place of the colour: inside the render size, a pixel whose history is there (motion vectors as DLSS gets them, render pixels after the title's scale, the frame before at `p + v` as `mvfg.hlsl` takes them; the reprojected depth within 10 %) and whose luminance is above `k` (1.25; 1.1 offline, as many stars taken away in game on an RTX 4070 Laptop) times the brightest history of the 3x3 texels around the reprojected place is scaled to that bound, hue and alpha kept, unless all 8 neighbours are above the bound too or it was bounded the 4 frames before; the history (luminance over the pre-exposure, blended with weight `alpha`, 0.9) takes the bounded value. Not the title's picture, on purpose: its own upscaler clips such spikes and DLSS keeps them as stars | Offline on 21 raw captures of the colour on an RTX 5090 (a reflecting wooden floor; samples above 1.3/1.5/2 times the pixel's median, in thousandths): none 71.4/37.4/13.5, the spatial clamp 70.4/36.1/12.0, this bound without the two release guards 32.8/8.4/1.9 (8.9 % of the reflection's pixels touched, 0.05 % of a plain wood patch, 94.6 % of the light kept). CPU tests of the rule and of the history's packing (`firefly::temporal::tests`); the shader compiles (FXC, `cs_5_1`). No GPU test and no in-game A/B yet |
| Dark points raised to the pixel's reprojected history | `LEONIDA_UPSCALER_SPIKE_CLAMP_LOW` (off; on or off apart from the high bound) | `crates/leonida-gpu/src/firefly/temporal.rs` (`record`, `SHADER`, `shader`), the same pass as the row above | The same history and guards the other way: a pixel whose luminance is under the darkest history of the 3x3 texels around the reprojected place over `k_low` (1.25) is brought up to that, the light it lacks added in the hue of its 8 neighbours, alpha kept, unless all 8 neighbours are under it too, it was raised the 4 frames before (the frames in a row counted one way, a bit of the history word; the depth keeps 13 of its 14 bits for it, 2^-10 against a tolerance of 10 %), or its luminance is under a thousandth of the bound (left as it is: no hue to keep). The shader is compiled with only the bounds that are on (`CLAMP_HIGH`, `CLAMP_LOW`); pixels brought down and raised are counted apart | CPU tests of the rule both ways, of the two switches apart and of the packing with the way (`firefly::temporal::tests`); the three permutations compile (FXC, `cs_5_1`). Asked after an in-game look on the high bound (dark points left under a parquet's reflection); no GPU test and no in-game A/B yet |

## Indirect dispatches of more than 65,535 groups

Direct3D 12 allows 65,535 thread groups in each dimension of a dispatch. The console has no such limit, and 893 of the
title's 2,682 compute programs read their group's number in x alone: they go through a list, of screen tiles, rays or
probes among others. What a group does with its number says how many a picture can ask for; 121 programs can pass the
limit at a render size the layer gives (`LONG` in `crates/leonida-gpu/src/indirect.rs`). Read from the title's code, the
worst case at each size (every tile of the picture in the list), past the limit in bold. (Five sessions of play at the
console's settings bound 41 of them.)

| Programs | Groups for each 16x16 tile | 1920x1080 | 2560x1440 | 3840x2160 |
|---|---|---|---|---|
| Final gather, light probes, the sun's shadows at one ray a pixel | 8 | 65,280 | **115,200** | **259,200** |
| Temporal resolves, upscales, water, decals, fire | 4 | 32,640 | 57,600 | **129,600** |
| Reflections: prepass, ray budget, ray bins, fallbacks; half the grid (the title's own below its highest level) | 1 | 8,160 | 14,400 | 32,400 |
| The same on the full grid (`full_reflections`) | 4 | 32,640 | 57,600 | **129,600** |
| Reflections: shader bins, rays, what they hit; half the grid | 2 | 16,320 | 28,800 | 64,800 |
| The same on the full grid | 8 | 65,280 | **115,200** | **259,200** |
| The screen probes' sorted rays (seen: 25,920 at 1712x960, as reckoned) | 4 | 32,736 | 57,720 | **130,880** |
| The same at the level above the console's (seen: 520,092 at 3840x2160) | 16 | **130,680** | **232,320** | **522,480** |
| The trail map's last pass | none: the map's own tiles | **65,536** | **65,536** | **65,536** |

What a card does with a longer record is its driver's to say: the runtime checks a direct `Dispatch`, not the record of an
indirect one. Measured (`cargo test -p leonida-gpu --lib -- --ignored --nocapture long_dispatch`), 600,000 groups asked
in x on a direct and on a compute queue:

| Card | Driver | Groups run |
|---|---|---|
| NVIDIA GeForce RTX 4070 Laptop | 32.0.16.2140 (621.40) | 600,000 |
| Intel Arc Graphics (integrated) | 31.0.101.5007 | 600,000 |
| Microsoft Basic Render Driver (software) | Windows 11 26300 | 65,535 |
| AMD | not measured | |

In y the RTX takes the low 16 bits (65,536 groups run none); the title's long lists are all in x. So a dispatch past the
limit loses nothing on the first two, and its last tiles, the bottom of the picture, on a card that does as the third.
Each start asks the card (`indirect/whole.rs`), and the 121 run in parts only where it cuts, each part told the number of
its first group (`USER_GROUP_BASE`) and only as many parts as the size the title renders at can fill. A dispatch in parts
charges nothing to the list's budget of the argument clamp: a list with the reflections, the gather and the resolves of a
3840x2160 picture would spend it before its last programs. What the records ask in play is looked at now and then
(`indirect/watch.rs`), and a program past the limit is named in the log.
