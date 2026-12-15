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
| A console wave64 program run as two host waves of 32 in groups of more than 32 threads exchanges between its halves through two banks of exchange dwords taken in turn, with one group barrier an exchange instead of two | `LEONIDA_PINGPONG_EXCHANGE` (on; `0` turns it off) | `crates/leonida-shader/src/emit/lower.rs` (`Lower::exchange_bank`, `Lower::exchange_halves`, the `v_readlane_b32` exchange), `bitcode.rs` (`Module::ping_pong_exchanges`); adapted from skuza-oss/vodka v0.7.2 | The barrier left out kept an exchange's stores from overtaking a slower thread's loads of the one before. With the bank alternating at every exchange on every path (a join where edges meet, loop headers included), two exchanges of the same bank have one of the other bank between them, whose barrier after its stores every thread passes only once it has read the earlier one: the same order. Every writer of the exchange dwords takes its bank; the stripped forms' and batched lane reads' dwords keep both barriers. The invariant it rests on, which the one-bank form already needs for its barriers to pair up: the two host waves of a console wave pass the same sequence of barriers (so they take the same bank at each exchange), and the console waves of a group take the same number of exchanges between two meetings. A block that is the test of a loop each lane leaves on its own counts among those every lane runs (`all`, where exchanges are made; `own_loop_tests` takes such blocks out only for the LDS accesses' barriers, `lower.rs` before `lds_meetings`), yet the two host waves may pass it a different number of times: a program with an exchange in such a block is lowered again whole with one bank and both barriers (`Stop::OneBank`), byte for byte as with the switch off, and so is one whose loops cannot be told (an indirect exit) | `ping_pong_exchanges_alternate_banks_on_every_path_and_drop_trailing_barriers` (`bitcode.rs`, banks along paths through a loop on the CPU); `pingpong_exchange_leaves_out_one_barrier_an_exchange_and_reads_the_same_lanes` and the loop, diamond, nested-loop, split-exchange and entry-loop cases beside it (`bitcode.rs`, banks along paths on the CPU); `pingpong_exchange_leaves_out_one_barrier_an_exchange_and_stores_the_same_bits` (`buffer_tests.rs`, hand-written GFX10 code in groups of 128: two lane reads across halves, a mask read as a number, a lane read in a loop of three; 64 groups 8 times, every thread's result as the CPU model and bit for bit the same off and on, RTX 4070 Laptop; WARP refuses this form's pipeline, switch off as on); `pingpong_exchange_falls_back_to_one_bank_where_the_second_does_not_fit` (byte for byte the switch off); `pingpong_exchange_keeps_one_bank_for_an_exchange_in_a_loop_each_lane_leaves` (a lane read in such a loop's test: nothing left out, byte for byte the switch off). In the game, 4K, DLSS Performance, ray tracing, ABBA: +3.4 % fps on an RTX 4070 Laptop; on an RTX 3090 +0.3 % fps, the slowest 10 % of frames +2.4 %, p99 -0.2 ms; the picture the same on both (captures by arm, no defect) |
| One raw load of two to four dwords for adjacent one-dword raw loads, where the code proves the first dword's byte on four bytes and the last one below 2^32; for that proof, the host's bounds on a view's shift (at most `0xfc`) and on a list entry's offset in the heap view (below 2^30) stated in the code | `LEONIDA_CONSTANTS_CBV` bit `8` (on) | `crates/leonida-shader/src/emit/bitcode/groups.rs` (`Module::group_raw_loads`), `shader.rs` (`Shader::finish`, `SHIFT_MASK`, `IN_HEAP_UNITS`), `lower.rs` (`Lower::shift_at`, `Lower::in_heap`) | See below | `groups::tests` (CPU); `a_table_view_s_fixed_dwords_are_read_in_fours_with_bit_8`, `a_heap_view_s_dwords_are_read_as_one_past_its_shift_with_bit_8` (emitted DXIL, validated by `dxil.dll`); `leonida-gpu` `every_view_shift_the_host_writes_keeps_its_bits_through_the_translator_s_mask`, `every_heap_view_offset_the_host_names_keeps_its_bits_through_the_translator_s_mask`; GPU test `groups_read_what_their_dwords_read_including_across_a_view_s_end` (RTX 3090, driver 621.40; WARP); in the game, an earlier form of the pass: A B B A runs on an RTX 3090 and an RTX 5070 Ti, one A B pair on an RTX 4070 Laptop ("Bit 8", point 6) |
| A table's constants read at fixed offsets in their first 32 KiB, of an entry all lanes share, through constant buffer views | `LEONIDA_CONSTANTS_CBV` bit `1` (on) | `lower.rs` (`Lower::table_constants`, `Lower::table_row`), `leonida-gpu` `descriptor/host.rs` (`HostHeap::window_whole`), `draw.rs` (`table_constants`), `barriers.rs` (`Read::widen_with`, `buffer_wait`), `list.rs` (`barrier`) | The row lies whole in a 64 KiB window the host makes only where all of it shows (constants are named in the heap view only there), or in the constant buffer view behind the constants' single slot, which has the raw view's bytes: the same bytes as the raw view. (An entry named as constants whose record is another view reads zeros there instead: see "Bit 1: an entry named as constants whose record is another view" below.) The constant cache is ordered after writes as the raw read is: every title entry kept as a global barrier (a buffer entry, and the global barrier of a depth texture with a colour twin) whose AccessAfter has SHADER_RESOURCE behind a sync D3D12 allows CONSTANT_BUFFER with (NON_PIXEL_SHADING included, by aggregation) also names CONSTANT_BUFFER, an entry outside the title's mappings or a pair no global barrier takes names every access, a title legacy barrier on a buffer gets a barrier of every access beside its UAV barrier, a copy on the card in a title list is followed by a barrier to every access (`Wait::CopyAfter`), and the fed heap's copies run in ExecuteCommandLists calls of the copy queue that the submission's queue waits for. (Entries with SyncBefore or SyncAfter NONE are dropped, for raw reads as for these.) | `constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets`, `shader_resource_reads_behind_every_shading_sync_are_constant_buffer_reads_with_bit_1`, `a_legacy_buffer_barrier_orders_constant_buffer_reads_with_bit_1`; GPU test `constants_are_the_same_raw_and_through_constant_buffer_views`; device test `shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device` (ignored); in the game, the picture identical with and without the bit on an RTX 4070, an RTX 3090, an RTX 5070 Ti and an RTX 5090 |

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
on the RTX 3090 against the previous default. Bit `8` became a default once an earlier form of it was measured on three
cards ("Bit 8", point 6).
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
   wraps) is read through to its sum for dwords of the same shift. The check above is taken on the first
   dword's sum (the offset the group's load reads at), not on its maximum. `Module::u32_bound` of a sum is
   the sum of its operands' bounds, or 2^32 - 1 where that does not fit, which the check refuses: so that
   sum does not wrap in exact arithmetic. The key holds the shift, so every dword of the group adds the
   same value `s`; with the same terms, each dword's own `off` is the first one's plus its bytes modulo
   2^32, and exactly so, since the first `off` plus the group's bytes stays below 2^32. So no dword's
   `off + s` wraps, and each maximum is its sum. (A wrapped sum that is small would not be enough: a dword
   of another shift with the same terms can wrap, which is why the shift is in the key.) A dword at byte 0
   is read at the shift itself (`shifted_in` gives the shift for the offset 0, and the clean-up folds
   `UMax(x, 0)` to `x` where an offset folds to 0): it is `0 + shift`, and joins the dwords of that shift.
   Where it is the first dword, the check bounds the shift itself, and the others' offsets are
   `4k + shift`, below 2^32. Where a maximum `UMax(off + v, off)` comes first, that `off` is 2^32 less
   the bytes between the two, so the bound of its sum does not fit and the check refuses the group. So
   this is exact for any value read as `0 + v`. A maximum of any other shape, and a minimum, are not read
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
   byte 0 (read at the shift itself; it lies inside the view in every case), and through the heap view.
   It passed on an RTX 3090 (driver 621.40) and on WARP.
6. **Measured, and why it is the default.** An earlier form of the pass was measured, one setting and one
   route each (the same save and drive in every run; each arm with its own warm translations and pipelines).
   That form read a shifted view through a compare and select, not `UMax`, and did not join a view's byte 0
   (the clean-up folded its `0 + shift` to the shift, which that matcher did not take); this code was not
   measured itself. On the whole book of one RTX 3090 run, translated as an NVIDIA host, this code removes
   719,651 loads and that form 696,918: fewer in no translation, more in 10,409 (the byte-0 joins).
   - RTX 3090 (driver 621.40), the 2.0.4 tree with bit `8`, one counted A B B A, A = the switch unset (then
     `7`), B = `15`; 1920x1088 rendered to 3840x2160, DLSS Performance preset K, ray tracing on, no frame
     generation, frame cap 60: 25.3 / 26.0 / 25.75 / 24.95 fps, +0.75 fps (+3.0 %); graphics queue median
     37.46 / 36.53 / 36.88 / 37.955 ms, -1.0 ms; p99 45.25 to 44.1 ms; no errors, no device loss, card memory
     unchanged. The second A run counted was the third try: the first (25.4 fps) was void, the drive's mod
     having stopped the benchmark at +467 s, and the second (25.1 fps) was void, the game's window not in
     front. With either of those as the second A the gain reads +2.1 % or +2.7 %; both B runs are above all
     four A runs.
   - RTX 5070 Ti, a batch build with bit `8` as of 71ae5e1c5 (19d7cebd8; another switch there stayed off),
     one A B B A of `15` against `7`: +0.41 fps (+1.1 %), graphics queue -0.37 ms. That is inside the card's
     spread between identical runs (0.29 to 0.50 fps), and its first pair gave +0.01 fps.
   - RTX 4070 Laptop, the pass at b3cf5a495, one A B pair: 17.4 to 18.0 fps (+3.4 %), as reported on the
     bridge (7728).

   Not measured: other settings and routes, AMD and Intel cards, Wine/VKD3D-Proton.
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

## Translator contract: host-specific forms

The translator lowers each console program for the host GPU it runs on. Most of what it
does is the same on every host; the rules below are forms that depend on the host's
vendor, and each says how it was confirmed. A form for one vendor must leave the DXIL of
every other host byte for byte as it was: that is what its test checks first.

The host's vendor and generation reach the translator from the host device
(`crates/leonida-gpu/src/host.rs`, before any program is translated) and, offline, from
`LEONIDA_HOST_AMD` / `LEONIDA_HOST_RDNA2` (`leonida translate`).

The translation cache's key hashes the translator's sources (`leonida_shader::sources`,
`crates/leonida-gpu/src/shader_cache.rs`), so any line added for AMD would change the key of
every NVIDIA player and make them translate and precompile everything again. The AMD code in
the translator's core sources therefore sits between `// amd-only: begin` and
`// amd-only: end` lines, and a line it replaces is kept as a `// amd-key: <line>` comment.
On a host where no AMD form is on, `sources()` gives each file without those parts, with its
`// amd-key:` lines as the lines they name, and without `emit/amd.rs`
(`emit::amd::key_sources`): the text from before the AMD forms, so the same key. On an AMD
host (or with a form switched on anywhere) it gives the files as they are and a last entry
naming the host and each form. A part marked so must only add code that does nothing with
every form off; anything else goes outside the marks, where it changes the key as before.
`crates/leonida-gpu/tests/translation_key_base.rs` compares the key's sources with those of
a git ref (`LEONIDA_KEY_BASE=<ref>`, SKIP without it).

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
| No live quads | `LEONIDA_NO_LIVE_QUADS` | A pixel program's killed lanes do not go on with their quad by asking it (`isHelperLane`, quad reads at the kill): they leave at the kill, or every lane goes on (next rule). | With the asking form AMD's Windows driver removed the device seconds into the world. | Translation tests of both kill forms exist already (`structure::without_live_quads`); the switch only picks between them. |
| Kills go on | `LEONIDA_KILLS_GO_ON` (off by default on RX 6000 cards too) | Under the rule above, a program whose kills sit where a quad's lanes are together has every lane go on past them, the killed ones until the export, which discards them; one that does not translate so leaves at the kill. | Leaving at the kill, the lanes beside a killed one lose their quad partners: undefined derivatives past it (thin stepped outlines above tree tops). Not run on RDNA 2 by the ports that had it. | `Lower::quad_live` answers true everywhere under it, as it does already at kills inside per-lane branches. |

Already the rule on every host and kept: a buffer's size query takes a non-uniform handle
of its own (an `amdxc64` crash otherwise; `Lower::size_view_handle`). Integer bit fields,
24-bit multiply-adds and high products have always been lowered as plain shifts, masks and
multiplies here (other ports had `dx.op` forms of them that crashed `amdxc64`).

Known open question for AMD hosts: a pixel program has no `WaveSize`; the translator
lowers its cross-lane code for 64 lanes on a 64-lane host, while the driver picks the
pixel stage's wave size. To be checked on a Radeon card first.
