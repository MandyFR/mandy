# Translator rules and their proofs

Each rule that changes the code a translated program runs, when the change cannot alter what the program
computes, is listed here with how that was confirmed. A rule that rests on a measurement names the test, its
head and the hardware it ran on.

| Rule | Switch (default) | Where | Why the result is the same | Confirmed by |
|---|---|---|---|---|
| No `UMin(offset, 0x7fffffc0)` on a raw load or store of 32-bit components through a descriptor heap view, when the access is one dword, or when the code bounds its offset by 2^32 less its width | `LEONIDA_CONSTANTS_CBV` bit `4` (on) | `crates/leonida-shader/src/emit/shader.rs` (`Shader::op`, `Shader::heap_access_bounded`), `bitcode.rs` (`Module::from_heap`, `Module::u32_bound`) | See below | Heap-bounds conformance test, 244 cases (`test/heap-view-bounds` at 3d0d51468), RTX 4070, RTX 4060, WARP; `heap_dwords_lose_their_bound_and_root_views_keep_it` |
| No `UMin(offset, limit)` where the code computes the offset so that it is at most the limit already | `LEONIDA_CONSTANTS_CBV` bit `2` (on) | `shader.rs` (`Shader::op`), `bitcode.rs` (`Module::u32_bound`) | `UMin(x, limit)` is `x` for every `x` at most `limit`: the same value on every host, root views included | `offsets_the_code_bounds`, `bounds_left_out_only_where_the_code_bounds_the_offset` |
| The legacy product (`v_mul_legacy_f32`, `v_mac_legacy_f32`, `v_mad_legacy_f32`) as the plain product where the factors prove it exact | `LEONIDA_LEGACY_MUL` (on) | `crates/leonida-shader/src/emit/lmul.rs`, `lower.rs` (`Lower::legacy_mul`) | A positive normal constant times a factor never -0 nor a negative denormal, or two finite factors never below +0 and never denormal: the zero test cannot change the result | `legacy_mul_tests` in `lower.rs` (both forms on the CPU over ±0, denormals, infinities and NaNs) |
| A table's constants read at fixed offsets in their first 32 KiB, of an entry all lanes share, through constant buffer views | `LEONIDA_CONSTANTS_CBV` bit `1` (on) | `lower.rs` (`Lower::table_constants`, `Lower::table_row`), `leonida-gpu` `descriptor/host.rs` (`HostHeap::window_whole`), `draw.rs` (`table_constants`), `barriers.rs` (`Read::widen_with`, `buffer_wait`), `list.rs` (`barrier`) | The row lies whole in a 64 KiB window the host makes only where all of it shows (constants are named in the heap view only there), or in the constant buffer view behind the constants' single slot, which has the raw view's bytes: the same bytes as the raw view. (An entry named as constants whose record is another view reads zeros there instead: see "Bit 1: an entry named as constants whose record is another view" below.) The constant cache is ordered after writes as the raw read is: every title entry kept as a global barrier (a buffer entry, and the global barrier of a depth texture with a colour twin) whose AccessAfter has SHADER_RESOURCE behind a sync D3D12 allows CONSTANT_BUFFER with (NON_PIXEL_SHADING included, by aggregation) also names CONSTANT_BUFFER, an entry outside the title's mappings or a pair no global barrier takes names every access, a title legacy barrier on a buffer gets a barrier of every access beside its UAV barrier, a copy on the card in a title list is followed by a barrier to every access (`Wait::CopyAfter`), and the fed heap's copies run in ExecuteCommandLists calls of the copy queue that the submission's queue waits for. (Entries with SyncBefore or SyncAfter NONE are dropped, for raw reads as for these.) | `constants_cbv_changes_only_rows_at_fixed_offsets_and_bounded_offsets`, `shader_resource_reads_behind_every_shading_sync_are_constant_buffer_reads_with_bit_1`, `a_legacy_buffer_barrier_orders_constant_buffer_reads_with_bit_1`; GPU test `constants_are_the_same_raw_and_through_constant_buffer_views`; device test `shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device` (ignored); in the game, the picture identical with and without the bit on an RTX 4070, an RTX 3090, an RTX 5070 Ti and an RTX 5090 |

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

The switch defaults to `7`, bits `1`, `2` and `4`. Bit `1` became a default once measured with the picture identical
on four cards: bit `1` alone +4.2 % fps on an RTX 4070 Laptop at 4K, +4.4 % on an RTX 5070 Ti, -0.45 ms on an RTX
5090, neutral on an RTX 3090, a loss on none; the whole batch with bit `1` is +13 % on the RTX 4070 Laptop and +6.9 %
on the RTX 3090 against the previous default. `LEONIDA_CONSTANTS_CBV=6` translates as the earlier default did (no constant buffer views, and the host
makes none), `LEONIDA_CONSTANTS_CBV=0` as before all three rules. `LEONIDA_CONSTANTS_CBV_ONLY=<file>` limits the
switch to the listed programs, for measurements only.
